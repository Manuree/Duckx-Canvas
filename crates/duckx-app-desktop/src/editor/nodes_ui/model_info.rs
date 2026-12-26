//! `info-circle` header action and manual-download Model Setup Guide popover
//! for custom nodes declaring `CustomParamKind::ModelFile` parameters.

use super::*;
use duckx_core::AppPaths;
use duckx_services::models::{MODEL_EXTENSIONS, ModelCategory, ModelRegistry};
use gpui_duckx::{Badge, Divider, FrameTier, to_hsla};

/// Allows only `http://` and `https://` URLs with no embedded whitespace or control characters.
pub(crate) fn is_safe_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    !rest.is_empty()
        && !trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
}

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
                    .frame_tier(FrameTier::Large)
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

        let gap_sm = px(theme.frame.gap(FrameTier::Small));
        let gap_md = px(theme.frame.gap(FrameTier::Medium));
        let pad_md = px(theme.frame.padding(FrameTier::Medium));

        // Header
        children.push(
            div()
                .flex()
                .flex_col()
                .gap(gap_md)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(gap_md)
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
                .min_w_0()
                .overflow_hidden()
                .gap(gap_md)
                .p(pad_md)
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
                        .gap(gap_md)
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
                        .gap(gap_md)
                        .child(UiText::new("Extensions:").xs().muted().theme(theme.clone()))
                        .child(UiText::new(ext_text).xs().theme(theme.clone())),
                );

            if !example_files.is_empty() {
                let mut ex_col = div()
                    .flex()
                    .flex_col()
                    .gap(gap_sm)
                    .child(UiText::new("Example file:").xs().muted().theme(theme.clone()));
                for file in example_files {
                    ex_col = ex_col.child(
                        div()
                            .px(gap_md)
                            .py(gap_sm)
                            .bg(to_hsla(theme.panel.bg))
                            .rounded(px(theme.frame.small.radius))
                            .child(UiText::new(file.clone()).xs().truncate().theme(theme.clone())),
                    );
                }
                slot_card = slot_card.child(ex_col);
            }

            if let Some(url) = source_url.as_deref().map(str::trim).filter(|s| is_safe_http_url(s)) {
                let open_url = url.to_string();
                let short_url = open_url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("HTTPS://")
                    .trim_start_matches("HTTP://")
                    .to_string();
                let display_url = if short_url.chars().count() > 38 {
                    let prefix: String = short_url.chars().take(37).collect();
                    format!("{prefix}…")
                } else {
                    short_url
                };
                slot_card = slot_card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(gap_md)
                        .child(UiText::new("Source:").xs().muted().theme(theme.clone()))
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new(display_url)
                                    .id(SharedString::from(format!(
                                        "{node_id_str}-model-src-{idx}"
                                    )))
                                    .icon("external-link")
                                    .small()
                                    .ghost()
                                    .tooltip(open_url.clone())
                                    .on_click(move |_, cx| {
                                        if is_safe_http_url(&open_url) {
                                            cx.open_url(&open_url);
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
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
                .gap(gap_md)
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

#[cfg(test)]
mod tests {
    use super::is_safe_http_url;

    #[test]
    fn is_safe_http_url_allows_only_clean_http_and_https() {
        assert!(is_safe_http_url("https://huggingface.co/example/model"));
        assert!(is_safe_http_url("http://example.com/weights"));
        assert!(is_safe_http_url("  HTTPS://example.org/path  "));

        assert!(!is_safe_http_url(""));
        assert!(!is_safe_http_url("   "));
        assert!(!is_safe_http_url("https://"));
        assert!(!is_safe_http_url("http://"));
        assert!(!is_safe_http_url("file:///C:/Windows/cmd.exe"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("ms-msdt:/id PCWDiagnostic"));
        assert!(!is_safe_http_url("https://example.com/a b"));
    }
}
