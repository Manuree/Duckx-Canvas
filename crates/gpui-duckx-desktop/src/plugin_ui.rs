//! Declarative Floating Island panel and modal views for add-on UI extensions (Task 9).
//!
//! Zero coupling to `duckx-core` / `duckx-services`: callers pass plain DTOs and receive
//! [`PluginUiEvent`] callbacks. Follows Nested Curves (`FrameTier::Island`), Tabler icons,
//! and theme tokens strictly.

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, div, px,
};
use gpui_duckx_primitives::{Button, ButtonVariant, Divider, Frame, Icon, to_hsla, ui_theme};
use gpui_duckx_theme::FrameTier;

/// Declarative widget item rendered inside [`plugin_floating_panel`] or [`plugin_form_modal`].
#[derive(Clone, Debug)]
pub enum PluginUiWidgetProps {
    Label {
        text: SharedString,
        muted: bool,
    },
    Button {
        action_id: SharedString,
        label: SharedString,
        icon: Option<SharedString>,
        primary: bool,
    },
    Toggle {
        key: SharedString,
        label: SharedString,
        checked: bool,
    },
    TextDisplay {
        key: SharedString,
        label: SharedString,
        value: SharedString,
    },
    Divider,
    Row {
        children: Vec<PluginUiWidgetProps>,
    },
    Section {
        title: SharedString,
        children: Vec<PluginUiWidgetProps>,
    },
}

/// Interaction event emitted by [`plugin_floating_panel`] / [`plugin_form_modal`].
#[derive(Clone, Debug)]
pub enum PluginUiEvent {
    ActionClicked { action_id: SharedString },
    ToggleChanged { key: SharedString, value: bool },
    Close,
    Confirm,
    Cancel,
}

pub type PluginUiEventCallback = Rc<dyn Fn(PluginUiEvent, &mut Window, &mut App)>;

/// Props for a Floating Island add-on panel.
pub struct PluginFloatingPanelProps {
    pub id: SharedString,
    pub title: SharedString,
    pub icon: SharedString,
    pub width: f32,
    pub widgets: Vec<PluginUiWidgetProps>,
    pub busy: bool,
    pub on_event: PluginUiEventCallback,
}

fn render_widget(
    widget: &PluginUiWidgetProps,
    id_prefix: &str,
    idx: usize,
    busy: bool,
    on_event: &PluginUiEventCallback,
    cx: &App,
) -> AnyElement {
    let (theme, _density) = ui_theme(cx);
    match widget {
        PluginUiWidgetProps::Label { text, muted } => {
            let color = if *muted {
                theme.text.muted
            } else {
                theme.text.primary
            };
            div()
                .text_xs()
                .text_color(to_hsla(color))
                .child(text.clone())
                .into_any_element()
        }
        PluginUiWidgetProps::Button {
            action_id,
            label,
            icon,
            primary,
        } => {
            let cb = Rc::clone(on_event);
            let aid = action_id.clone();
            let mut btn = Button::new(SharedString::from(format!("{id_prefix}-btn-{idx}-{action_id}")))
                .label(label.clone())
                .variant(if *primary {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .disabled(busy)
                .on_click(move |window, cx| {
                    cb(
                        PluginUiEvent::ActionClicked {
                            action_id: aid.clone(),
                        },
                        window,
                        cx,
                    );
                });
            if let Some(ic) = icon {
                btn = btn.icon(ic.clone());
            }
            btn.into_any_element()
        }
        PluginUiWidgetProps::Toggle {
            key,
            label,
            checked,
        } => {
            let cb = Rc::clone(on_event);
            let k = key.clone();
            let next_val = !*checked;
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(theme.text.primary))
                        .child(label.clone()),
                )
                .child(
                    Button::new(SharedString::from(format!("{id_prefix}-tgl-{idx}-{key}")))
                        .label(if *checked { "On" } else { "Off" })
                        .variant(if *checked {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(move |window, cx| {
                            cb(
                                PluginUiEvent::ToggleChanged {
                                    key: k.clone(),
                                    value: next_val,
                                },
                                window,
                                cx,
                            );
                        }),
                )
                .into_any_element()
        }
        PluginUiWidgetProps::TextDisplay { key, label, value } => div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(theme.text.muted))
                    .child(label.clone()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-txt-{idx}-{key}")))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px((theme.frame.medium.radius - 4.0).max(4.0)))
                    .border_1()
                    .border_color(to_hsla(theme.border))
                    .text_xs()
                    .text_color(to_hsla(theme.text.primary))
                    .child(value.clone()),
            )
            .into_any_element(),
        PluginUiWidgetProps::Divider => Divider::horizontal().into_any_element(),
        PluginUiWidgetProps::Row { children } => {
            let mut row = div().flex().flex_row().items_center().gap(px(6.0));
            for (ci, child) in children.iter().enumerate() {
                row = row.child(render_widget(
                    child,
                    &format!("{id_prefix}-r{idx}"),
                    ci,
                    busy,
                    on_event,
                    cx,
                ));
            }
            row.into_any_element()
        }
        PluginUiWidgetProps::Section { title, children } => {
            let mut col = div().flex().flex_col().gap(px(6.0)).child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(theme.text.muted))
                    .child(title.clone()),
            );
            for (ci, child) in children.iter().enumerate() {
                col = col.child(render_widget(
                    child,
                    &format!("{id_prefix}-s{idx}"),
                    ci,
                    busy,
                    on_event,
                    cx,
                ));
            }
            col.into_any_element()
        }
    }
}

/// Renders a declarative Floating Island Panel for an add-on.
pub fn plugin_floating_panel(props: PluginFloatingPanelProps, cx: &App) -> AnyElement {
    let (theme, _density) = ui_theme(cx);
    let close_cb = Rc::clone(&props.on_event);

    let mut body = div().flex().flex_col().gap(px(8.0)).w_full();
    for (idx, w) in props.widgets.iter().enumerate() {
        body = body.child(render_widget(
            w,
            props.id.as_ref(),
            idx,
            props.busy,
            &props.on_event,
            cx,
        ));
    }

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(theme.frame.gap(FrameTier::Medium)))
        .pb(px(theme.frame.medium.padding))
        .border_b_1()
        .border_color(to_hsla(theme.border))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .child(Icon::new(props.icon.clone()).color(theme.text.muted))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(theme.text.primary))
                        .child(props.title.clone()),
                ),
        )
        .child(Button::close().on_click(move |window, cx| {
            close_cb(PluginUiEvent::Close, window, cx);
        }));

    Frame::floating()
        .child(
            Frame::medium()
                .transparent()
                .col()
                .width(px(props.width.clamp(200.0, 460.0)))
                .child(header)
                .child(body),
        )
        .into_any_element()
}

/// Props for a declarative add-on modal dialog.
pub struct PluginFormModalProps {
    pub id: SharedString,
    pub title: SharedString,
    pub width: f32,
    pub confirm_label: SharedString,
    pub cancel_label: SharedString,
    pub widgets: Vec<PluginUiWidgetProps>,
    pub busy: bool,
    pub on_event: PluginUiEventCallback,
}

/// Renders a declarative add-on modal dialog using Floating Island framing.
pub fn plugin_form_modal(props: PluginFormModalProps, cx: &App) -> AnyElement {
    let (theme, _density) = ui_theme(cx);
    let cancel_cb = Rc::clone(&props.on_event);
    let confirm_cb = Rc::clone(&props.on_event);
    let close_cb = Rc::clone(&props.on_event);

    let mut body = div().flex().flex_col().gap(px(8.0)).w_full();
    for (idx, w) in props.widgets.iter().enumerate() {
        body = body.child(render_widget(
            w,
            props.id.as_ref(),
            idx,
            props.busy,
            &props.on_event,
            cx,
        ));
    }

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .pb(px(8.0))
        .border_b_1()
        .border_color(to_hsla(theme.border))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(theme.text.primary))
                .child(props.title.clone()),
        )
        .child(Button::close().on_click(move |window, cx| {
            close_cb(PluginUiEvent::Cancel, window, cx);
        }));

    let footer = div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .pt(px(8.0))
        .border_t_1()
        .border_color(to_hsla(theme.border))
        .child(
            Button::new(SharedString::from(format!("{}-cancel", props.id)))
                .label(props.cancel_label.clone())
                .variant(ButtonVariant::Secondary)
                .on_click(move |window, cx| {
                    cancel_cb(PluginUiEvent::Cancel, window, cx);
                }),
        )
        .child(
            Button::new(SharedString::from(format!("{}-confirm", props.id)))
                .label(props.confirm_label.clone())
                .variant(ButtonVariant::Primary)
                .disabled(props.busy)
                .on_click(move |window, cx| {
                    confirm_cb(PluginUiEvent::Confirm, window, cx);
                }),
        );

    Frame::modal()
        .child(
            Frame::medium()
                .transparent()
                .col()
                .width(px(props.width.clamp(280.0, 640.0)))
                .child(header)
                .child(body)
                .child(footer),
        )
        .into_any_element()
}
