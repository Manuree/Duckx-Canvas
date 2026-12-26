//! `info-circle` header action and manual-download Model Setup Guide popover
//! for custom nodes declaring `CustomParamKind::ModelFile` parameters.

use super::*;
use duckx_core::AppPaths;
use duckx_services::models::{MODEL_EXTENSIONS, ModelCategory, ModelRegistry};
use gpui_duckx::{Badge, Divider, to_hsla};

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_model_info_header_action(
        &self,
        obj_id: ObjectId,
        node_id_str: &SharedString,
        custom: &CustomNodeData,
        pinned: bool,
        zoom: f32,
        content_scale: f32,
        theme: &Theme,
        density: Density,
        view: &gpui::Entity<Self>,
    ) -> AnyElement {
        let info_open = self.nodes.model_info_popover == Some(obj_id);
        let header_theme = if pinned {
            theme.clone()
        } else {
            theme.scaled(zoom * content_scale)
        };

        let trigger = Button::icon_square("info-circle")
            .id(SharedString::from(format!("{node_id_str}-model-info")))
            .small()
            .ghost()
            .selected(info_open)
            .tooltip("Model download & setup info")
            .on_click({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        let was_open = this.nodes.model_info_popover == Some(obj_id);
                        this.nodes.output_popover = None;
                        this.nodes.color_ramp_tools_popover = None;
                        this.nodes.model_info_popover = (!was_open).then_some(obj_id);
                        cx.notify();
                    });
                }
            })
            .theme(header_theme)
            .density(density);

        let children = if info_open {
            self.build_model_info_popover_children(node_id_str, custom, theme, density, view)
        } else {
            Vec::new()
        };

        div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Popover::new(SharedString::from(format!("{node_id_str}-model-info-pop")))
                    .trigger(trigger)
                    .open(info_open)
                    .placement(PopoverPlacement::BottomRight)
                    .width(px(340.0))
                    .col()
                    .on_close({
                        let v = view.clone();
                        move |_, cx| {
                            v.update(cx, |this, cx| {
                                if this.nodes.model_info_popover == Some(obj_id) {
                                    this.nodes.model_info_popover = None;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density)
                    .children(children),
            )
            .into_any_element()
    }

    fn build_model_info_popover_children(
        &self,
        node_id_str: &SharedString,
        custom: &CustomNodeData,
        theme: &Theme,
        density: Density,
        view: &gpui::Entity<Self>,
    ) -> Vec<AnyElement> {
        let mut children: Vec<AnyElement> = Vec::new();

        // Header
        children.push(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Icon::new("info-circle")
                                .size(px(14.0))
                                .color(theme.accent)
                                .theme(theme.clone()),
                        )
                        .child(
                            UiText::new("Model Setup Guide")
                                .sm()
                                .semibold()
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    UiText::new(
                        "Download weights manually and place them in the folder below. Duckx does not auto-download models.",
                    )
                    .xs()
                    .muted()
                    .theme(theme.clone()),
                )
                .into_any_element(),
        );

        children.push(Divider::horizontal().theme(theme.clone()).into_any_element());

        // Per-slot ModelFile cards
        for (idx, def) in custom.param_defs.iter().enumerate() {
            let CustomParamKind::ModelFile {
                category,
                extensions,
                source_url,
                example_files,
                hint,
            } = &def.kind
            else {
                continue;
            };
            let cat = ModelCategory::parse(category).unwrap_or(ModelCategory::Custom);
            let folder_label = format!("models/{}/", cat.dir_name());
            let ext_text = if extensions.is_empty() {
                MODEL_EXTENSIONS
                    .iter()
                    .map(|e| format!(".{e}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                extensions
                    .iter()
                    .map(|e| format!(".{}", e.trim().trim_start_matches('.')))
                    .collect::<Vec<_>>()
                    .join(", ")
            };

            let mut slot_card = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(8.0))
                .bg(to_hsla(theme.field.bg))
                .border_1()
                .border_color(to_hsla(theme.border))
                .rounded(px(theme.frame.medium.radius))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            UiText::new(def.label.clone())
                                .xs()
                                .semibold()
                                .theme(theme.clone()),
                        )
                        .child(
                            Badge::new(folder_label)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.0))
                        .child(UiText::new("Extensions:").xs().muted().theme(theme.clone()))
                        .child(UiText::new(ext_text).xs().theme(theme.clone())),
                );

            if !example_files.is_empty() {
                let mut ex_col = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(UiText::new("Example file:").xs().muted().theme(theme.clone()));
                for file in example_files {
                    ex_col = ex_col.child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .bg(to_hsla(theme.panel.bg))
                            .rounded(px(theme.frame.small.radius))
                            .child(UiText::new(file.clone()).xs().theme(theme.clone())),
                    );
                }
                slot_card = slot_card.child(ex_col);
            }

            if let Some(url) = source_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let open_url = url.to_string();
                let short_url = open_url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .to_string();
                slot_card = slot_card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(UiText::new("Source:").xs().muted().theme(theme.clone()))
                        .child(
                            Button::new(short_url)
                                .id(SharedString::from(format!(
                                    "{node_id_str}-model-src-{idx}"
                                )))
                                .icon("external-link")
                                .small()
                                .ghost()
                                .tooltip("Open model page in browser")
                                .on_click(move |_, cx| {
                                    cx.open_url(&open_url);
                                })
                                .theme(theme.clone())
                                .density(density),
                        ),
                );
            }

            if let Some(note) = hint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                slot_card = slot_card.child(
                    UiText::new(note.to_string())
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                );
            }

            children.push(slot_card.into_any_element());
        }

        children.push(Divider::horizontal().theme(theme.clone()).into_any_element());

        // Footer actions
        children.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    Button::new("Open Models Folder")
                        .id(SharedString::from(format!("{node_id_str}-open-models")))
                        .icon("folder")
                        .small()
                        .on_click(|_, cx| {
                            let dir = AppPaths::resolve().models_dir();
                            let _ = ModelRegistry::ensure_standard_dirs(&dir);
                            cx.reveal_path(&dir);
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new("Refresh")
                        .id(SharedString::from(format!("{node_id_str}-refresh-models")))
                        .icon("refresh")
                        .small()
                        .ghost()
                        .on_click({
                            let v = view.clone();
                            move |_, cx| {
                                v.update(cx, |this, cx| {
                                    this.ai.refresh_model_registry();
                                    cx.notify();
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element(),
        );

        children
    }
}
