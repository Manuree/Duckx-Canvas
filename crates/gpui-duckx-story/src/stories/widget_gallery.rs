//! egui.rs-inspired "Widget Gallery (All)" overview displaying every component
//! with its name, file path, copy action, and live interactive preview.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, point, px, size,
};
use gpui_duckx::{
    AssetsPanel, Badge, Button, CanvasHandle, CanvasShape, CanvasStage, Checkbox, Color,
    ColorPicker, Column, Combobox, ContextMenu, Density, Divider, DrivenBadge, Dropdown,
    DropdownOption, Elevation, FindModal, Frame, Icon, Modal, NodeCard, NodeField,
    NodeSocketOverlay, NumberInput, ObjectBar, Popover, PopoverPlacement, ProgressBar, Row,
    SegmentedControl, SegmentedOption, SelectionMarquee, SelectionOverlay, SettingsModal, Slider,
    Snackbar, SnackbarKind, SocketDefUi, SocketPicker, SocketTypeUi, Submenu, SubmenuItem,
    SurfaceKind, Switch, Text, TextInput, ThemeEditorEvent, ToggleButton, ToolDock, Tooltip,
    VectorInput, WindowTitleBar, chrome_layout as layout, to_hsla,
};

use crate::state::StoryId;
use crate::stories::{bind, bind0, copy_to_clipboard, section_card};
use crate::story_shell::StoryApp;

fn widget_row(
    story: StoryId,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    preview: impl IntoElement,
) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let copy_ref = format!("{} ({})", story.label(), story.file_path());
    let is_copied = app
        .state
        .last_copied
        .as_deref()
        .is_some_and(|c| c == copy_ref || c == story.file_path());

    let left = div().w(px(268.0)).flex_shrink_0().child(
        Column::new()
            .fill()
            .gap_medium()
            .theme(theme.clone())
            .child(
                Row::new()
                    .gap_medium()
                    .theme(theme.clone())
                    .child(
                        Button::new(story.label())
                            .id(SharedString::from(format!("wg-open-{}", story.label())))
                            .compact()
                            .icon(story.icon())
                            .on_click(bind0(cx, move |this, _, cx| {
                                this.state.active_story = story;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square(if is_copied { "check" } else { "copy" })
                            .id(SharedString::from(format!("wg-copy-{}", story.label())))
                            .compact()
                            .selected(is_copied)
                            .tooltip("Copy Component Name & File Path")
                            .on_click(bind0(cx, move |this, _, cx| {
                                copy_to_clipboard(this, copy_ref.clone(), cx);
                            }))
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .child(
                Text::new(story.file_path())
                    .xs()
                    .mono()
                    .muted()
                    .theme(theme.clone()),
            ),
    );

    Row::new()
        .fill()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(left)
        .child(div().flex_1().min_w_0().child(preview))
        .into_any_element()
}

fn table_card(
    title: &'static str,
    subtitle: &'static str,
    rows: Vec<AnyElement>,
    app: &StoryApp,
) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let mut table = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density);

    let last = rows.len().saturating_sub(1);
    for (ix, row) in rows.into_iter().enumerate() {
        table = table.child(row);
        if ix < last {
            table = table.child(Divider::horizontal().theme(theme.clone()));
        }
    }

    section_card(title, subtitle, theme, density, table)
}

pub fn render(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    // Top egui.rs-style banner with global state toggles
    let mut toggles = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Switch::new("wg-disabled", dis)
                .label("Disabled")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.story_disabled = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("wg-driven", drv)
                .label("Driven (Node link)")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.story_driven = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("wg-touch", density == Density::Touch)
                .label("Touch Density (44px)")
                .on_toggle(bind(cx, |this, on, _, cx| {
                    this.state.density_override =
                        Some(if on { Density::Touch } else { Density::Desktop });
                    this.sync_theme_global(cx);
                }))
                .theme(theme.clone())
                .density(density),
        );

    if let Some(ref copied) = app.state.last_copied {
        toggles = toggles.child(
            Badge::new(format!("Copied: {copied}"))
                .icon("check")
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }

    let banner = Frame::large()
        .surface(SurfaceKind::Panel)
        .elevation(Elevation::Dock)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .fill()
                        .justify_between()
                        .wrap()
                        .theme(theme.clone())
                        .child(
                            Row::new()
                                .gap_large()
                                .theme(theme.clone())
                                .child(
                                    Icon::new("layout-grid")
                                        .size(px(sizes.icon_lg))
                                        .color(theme.accent)
                                        .theme(theme.clone()),
                                )
                                .child(
                                    Text::new("gpui-duckx — All Components")
                                        .xl()
                                        .semibold()
                                        .primary()
                                        .theme(theme.clone()),
                                ),
                        )
                        .child(
                            Badge::new(format!("{} components", StoryId::ALL.len() - 1))
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(
                    Text::new(
                        "Click any component name to open its dedicated playground, or click the copy icon to copy its Component Name & File Path.",
                    )
                    .sm()
                    .muted()
                    .theme(theme.clone()),
                ),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(toggles),
        )
        .into_any_element();

    // 1. gpui-duckx-primitives rows
    let frame_preview = Frame::medium()
        .surface(SurfaceKind::Panel)
        .bordered(true)
        .row()
        .align_center()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::small()
                .surface(SurfaceKind::Floating)
                .bordered(true)
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(
                    div()
                        .px(px(sizes.inset_x_compact))
                        .h(px(sizes.chip))
                        .flex()
                        .items_center()
                        .child(
                            Text::new(format!(
                                "Large R={:.0} · Medium R={:.0} · Small R={:.0}",
                                theme.frame.large.radius,
                                theme.frame.medium.radius,
                                theme.frame.small.radius,
                            ))
                            .xs()
                            .mono()
                            .primary()
                            .theme(theme.clone()),
                        ),
                ),
        );

    let layout_preview = Row::new()
        .gap_large()
        .theme(theme.clone())
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Column A")
                        .sm()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Item 1 · Item 2")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
        )
        .child(Divider::vertical().length(px(28.0)).theme(theme.clone()))
        .child(
            Row::new()
                .gap_medium()
                .theme(theme.clone())
                .child(Badge::new("Row 1").theme(theme.clone()).density(density))
                .child(
                    Badge::new("Row 2")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let text_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Text::new("XL Heading")
                .xl()
                .semibold()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new("Base Body")
                .base()
                .secondary()
                .theme(theme.clone()),
        )
        .child(Text::new("Small Muted").sm().muted().theme(theme.clone()))
        .child(
            Text::new("Mono Token")
                .sm()
                .mono()
                .active()
                .theme(theme.clone()),
        );

    let icon_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Icon::new("sparkles")
                .size(px(sizes.icon))
                .color(theme.accent)
                .theme(theme.clone()),
        )
        .child(
            Icon::new("star")
                .filled()
                .size(px(sizes.icon))
                .color(theme.accent)
                .theme(theme.clone()),
        )
        .child(
            Icon::new("heart")
                .filled()
                .size(px(sizes.icon))
                .color(theme.status.error)
                .theme(theme.clone()),
        )
        .child(
            Icon::new("palette")
                .size(px(sizes.icon))
                .color(theme.text.primary)
                .theme(theme.clone()),
        )
        .child(
            Icon::new("plug-connected")
                .size(px(sizes.icon))
                .color(theme.node.driven_fg)
                .theme(theme.clone()),
        )
        .child(
            Icon::new("settings")
                .size(px(sizes.icon))
                .color(theme.text.secondary)
                .theme(theme.clone()),
        );

    let button_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Button::new(format!("Primary ({})", app.state.btn_clicks))
                .id("wg-btn-primary")
                .primary()
                .icon("plus")
                .disabled(dis)
                .driven(drv)
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.btn_clicks += 1;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Secondary")
                .id("wg-btn-sec")
                .icon("palette")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Ghost")
                .id("wg-btn-ghost")
                .ghost()
                .icon("sparkles")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Danger")
                .id("wg-btn-danger")
                .danger(true)
                .icon("trash")
                .disabled(dis)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Medium")
                .id("wg-btn-medium")
                .medium()
                .icon("adjustments-horizontal")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Small")
                .id("wg-btn-small")
                .small()
                .icon("bolt")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("copy")
                .id("wg-btn-sq")
                .disabled(dis)
                .driven(drv)
                .tooltip("IconSquare")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::toolbar_icon("pointer")
                .id("wg-btn-tb")
                .selected(true)
                .disabled(dis)
                .tooltip("Toolbar")
                .theme(theme.clone())
                .density(density),
        );

    let toggle_btn_preview = ToggleButton::new(
        "wg-togbtn",
        if app.state.ctrl_toggle {
            "Snap to Guides: On"
        } else {
            "Snap to Guides: Off"
        },
        app.state.ctrl_toggle,
    )
    .icon("bolt")
    .disabled(dis)
    .on_toggle(bind(cx, |this, v, _, cx| {
        this.state.ctrl_toggle = v;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let seg_preview = SegmentedControl::new(
        "wg-seg",
        vec![
            SegmentedOption::new("Outline").icon("square"),
            SegmentedOption::new("Fill").icon("palette"),
            SegmentedOption::new("Both").icon("sparkles"),
        ],
        app.state.ctrl_seg_h,
    )
    .disabled(dis)
    .on_select(bind(cx, |this, ix, _, cx| {
        this.state.ctrl_seg_h = ix;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let switch_preview = Switch::new("wg-sw", app.state.ctrl_switch)
        .label(if app.state.ctrl_switch {
            "Grid Enabled"
        } else {
            "Grid Hidden"
        })
        .disabled(dis)
        .driven(drv)
        .on_toggle(bind(cx, |this, v, _, cx| {
            this.state.ctrl_switch = v;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let checkbox_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Checkbox::new("wg-ck", app.state.ctrl_checkbox)
                .label("Preserve Aspect")
                .indeterminate(app.state.ctrl_checkbox_indeterminate)
                .disabled(dis)
                .driven(drv)
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_checkbox = v;
                    this.state.ctrl_checkbox_indeterminate = false;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Checkbox::new("wg-ck-indet", false)
                .label("Indeterminate")
                .indeterminate(true)
                .disabled(dis)
                .theme(theme.clone())
                .density(density),
        );

    let slider_preview = div().w(px(280.0)).child(
        Slider::new("wg-slider", app.state.ctrl_slider, 0.0..=1.0)
            .label("Opacity")
            .precision(2)
            .disabled(dis)
            .driven(drv)
            .on_change(bind(cx, |this, v, _, cx| {
                this.state.ctrl_slider = v;
                this.state.ctrl_progress = v;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
    );

    let number_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            NumberInput::new("wg-num", app.state.ctrl_number, 0.0..=100.0)
                .label("R")
                .unit("px")
                .step(1.0)
                .precision(0)
                .width(px(140.0))
                .tooltip("Corner Radius")
                .disabled(dis)
                .driven(drv)
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.ctrl_number = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            NumberInput::new("wg-num-bare", app.state.ctrl_number, 0.0..=100.0)
                .unit("px")
                .step(1.0)
                .precision(0)
                .show_steppers(false)
                .width(px(84.0))
                .tooltip("Corner Radius")
                .tooltip_description("Drag or 2× click")
                .disabled(dis)
                .driven(drv)
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.ctrl_number = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let vector_preview = VectorInput::vec2("wg-vec2", app.state.ctrl_vec2, 0.0..=2000.0)
        .axes(["W", "H"])
        .show_axis_colors(true)
        .unit("px")
        .step(1.0)
        .precision(0)
        .linkable(true)
        .linked(app.state.ctrl_vec2_linked)
        .compact()
        .width(px(280.0))
        .disabled(dis)
        .driven(drv)
        .on_change_vec2(bind(cx, |this, v, _, cx| {
            this.state.ctrl_vec2 = v;
            cx.notify();
        }))
        .on_toggle_link(bind(cx, |this, l, _, cx| {
            this.state.ctrl_vec2_linked = l;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let text_input_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            div().w(px(260.0)).child(
                TextInput::new("wg-text", app.state.ctrl_text.clone())
                    .icon("search")
                    .placeholder("Click & type…")
                    .clearable(true)
                    .disabled(dis)
                    .driven(drv)
                    .focus_handle(app.state.ctrl_text_focus.clone())
                    .on_change(bind(cx, |this, s, _, cx| {
                        this.state.ctrl_text = s;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .child(
            div().w(px(260.0)).child(
                TextInput::new("wg-text-plain", app.state.ctrl_text_plain.clone())
                    .placeholder("Click & type (no icon)…")
                    .clearable(true)
                    .disabled(dis)
                    .driven(drv)
                    .focus_handle(app.state.ctrl_text_plain_focus.clone())
                    .on_change(bind(cx, |this, s, _, cx| {
                        this.state.ctrl_text_plain = s;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            ),
        );

    let dropdown_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Dropdown::new(
                "wg-dropdown-blend",
                vec![
                    DropdownOption::new("normal", "Normal").icon("circle"),
                    DropdownOption::new("multiply", "Multiply").icon("blend-mode"),
                    DropdownOption::new("screen", "Screen").icon("sparkles"),
                    DropdownOption::new("overlay", "Overlay").icon("layers-subtract"),
                ],
                app.state.ctrl_dropdown_blend.clone(),
            )
            .width(px(210.0))
            .clearable(true)
            .disabled(dis)
            .driven(drv)
            .on_select(bind(cx, |this, val, _, cx| {
                this.state.ctrl_dropdown_blend = Some(val);
                cx.notify();
            }))
            .on_clear(bind0(cx, |this, _, cx| {
                this.state.ctrl_dropdown_blend = None;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        )
        .child(
            Dropdown::new(
                "wg-dropdown-font",
                vec![
                    DropdownOption::new("Google Sans", "Google Sans").icon("typography"),
                    DropdownOption::new("Kanit", "Kanit").icon("language"),
                    DropdownOption::new("CaskaydiaMono", "CaskaydiaMono Nerd Font").icon("code"),
                    DropdownOption::new("Inter", "Inter").icon("typography"),
                    DropdownOption::new("JetBrains Mono", "JetBrains Mono").icon("code"),
                ],
                app.state.ctrl_dropdown_font.clone(),
            )
            .searchable(true)
            .compact()
            .width(px(210.0))
            .disabled(dis)
            .driven(drv)
            .on_select(bind(cx, |this, val, _, cx| {
                this.state.ctrl_dropdown_font = Some(val);
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        );

    let combobox_preview = Combobox::new(
        "wg-combobox",
        vec![
            DropdownOption::new("invert", "Invert").icon("contrast-2"),
            DropdownOption::new("levels", "Levels").icon("adjustments"),
            DropdownOption::new("math", "Math").icon("cpu"),
        ],
        app.state.ctrl_combobox.clone(),
    )
    .placeholder("Search nodes…")
    .width(px(210.0))
    .disabled(dis)
    .driven(drv)
    .on_select(bind(cx, |this, val, _, cx| {
        this.state.ctrl_combobox = Some(val);
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let color_picker_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            ColorPicker::new("wg-cp-swatch", app.state.ctrl_color)
                .open(app.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch"))
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch") {
                        this.state.ctrl_trigger_open = None;
                    } else {
                        this.state.ctrl_trigger_open = Some("wg-cp-swatch".into());
                    }
                    cx.notify();
                }))
                .on_close(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch") {
                        this.state.ctrl_trigger_open = None;
                        cx.notify();
                    }
                }))
                .on_change(bind(cx, |this, c, _, cx| {
                    this.state.ctrl_color = c;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ColorPicker::new("wg-cp-swatch-outline", app.state.ctrl_color)
                .outline(true)
                .tooltip("Stroke")
                .open(app.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-outline"))
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-outline") {
                        this.state.ctrl_trigger_open = None;
                    } else {
                        this.state.ctrl_trigger_open = Some("wg-cp-swatch-outline".into());
                    }
                    cx.notify();
                }))
                .on_close(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-outline") {
                        this.state.ctrl_trigger_open = None;
                        cx.notify();
                    }
                }))
                .on_change(bind(cx, |this, c, _, cx| {
                    this.state.ctrl_color = c;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ColorPicker::fill("wg-cp-swatch-fill", app.state.ctrl_fill.clone())
                .open(app.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-fill"))
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .custom_gradients(app.state.ctrl_saved_gradients.clone())
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-fill") {
                        this.state.ctrl_trigger_open = None;
                    } else {
                        this.state.ctrl_trigger_open = Some("wg-cp-swatch-fill".into());
                    }
                    cx.notify();
                }))
                .on_close(bind0(cx, |this, _, cx| {
                    if this.state.ctrl_trigger_open.as_deref() == Some("wg-cp-swatch-fill") {
                        this.state.ctrl_trigger_open = None;
                        cx.notify();
                    }
                }))
                .on_fill_change(bind(cx, |this, f, _, cx| {
                    this.state.ctrl_fill = f;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_add_gradient(bind(cx, |this, g, _, cx| {
                    if this.state.add_saved_gradient(g) {
                        cx.notify();
                    }
                }))
                .on_remove_gradient(bind(cx, |this, g, _, cx| {
                    if this.state.remove_saved_gradient(&g) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ColorPicker::new("wg-cp", app.state.ctrl_color)
                .label("Solid")
                .show_hex(true)
                .open(app.state.ctrl_picker_open)
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    this.state.ctrl_picker_open = !this.state.ctrl_picker_open;
                    cx.notify();
                }))
                .on_change(bind(cx, |this, c, _, cx| {
                    this.state.ctrl_color = c;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ColorPicker::fill("wg-cp-fill", app.state.ctrl_fill.clone())
                .label("Gradient")
                .show_hex(true)
                .open(app.state.ctrl_fill_picker_open)
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .custom_gradients(app.state.ctrl_saved_gradients.clone())
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    this.state.ctrl_fill_picker_open = !this.state.ctrl_fill_picker_open;
                    cx.notify();
                }))
                .on_fill_change(bind(cx, |this, f, _, cx| {
                    this.state.ctrl_fill = f;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_add_gradient(bind(cx, |this, g, _, cx| {
                    if this.state.add_saved_gradient(g) {
                        cx.notify();
                    }
                }))
                .on_remove_gradient(bind(cx, |this, g, _, cx| {
                    if this.state.remove_saved_gradient(&g) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        );

    let popover_preview = Popover::new("wg-popover")
        .trigger(
            Button::new("Open Popover")
                .id("wg-pop-btn")
                .compact()
                .icon("anchor")
                .selected(app.state.ctrl_popover_gallery_open)
                .disabled(dis)
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.ctrl_popover_gallery_open = !this.state.ctrl_popover_gallery_open;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .open(app.state.ctrl_popover_gallery_open && !dis)
        .placement(PopoverPlacement::BottomCenter)
        .frame(Frame::medium().row().align_center())
        .on_close(bind0(cx, |this, _, cx| {
            this.state.ctrl_popover_gallery_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Radius")
                        .xs()
                        .secondary()
                        .nowrap()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("{:.0}", app.state.ctrl_popover_radius))
                        .mono()
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let submenu_preview = Submenu::new(
        "wg-submenu",
        vec![
            SubmenuItem::action("rect", "Rectangle")
                .icon("square")
                .shortcut("R"),
            SubmenuItem::action("ellipse", "Ellipse")
                .icon("circle")
                .shortcut("E"),
            SubmenuItem::action("polygon", "Polygon")
                .icon("hexagon")
                .shortcut("H"),
        ],
    )
    .trigger(
        Button::toolbar_icon("circle-square")
            .id("wg-submenu-btn")
            .frame_tier(gpui_duckx::FrameTier::Medium)
            .selected(app.state.submenu_gallery_open)
            .disabled(dis)
            .on_click(bind0(cx, |this, _, cx| {
                this.state.submenu_gallery_open = !this.state.submenu_gallery_open;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
    )
    .open(app.state.submenu_gallery_open && !dis)
    .active_id(Some(app.state.submenu_selected_shape.clone()))
    .placement(PopoverPlacement::RightTop)
    .on_select(bind(cx, |this, id, _, cx| {
        this.state.submenu_selected_shape = id;
        cx.notify();
    }))
    .on_close(bind0(cx, |this, _, cx| {
        this.state.submenu_gallery_open = false;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let tooltip_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Tooltip::new("Rectangle Tool")
                .description("R")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Hover for Tooltip")
                .id("wg-tip-hover")
                .compact()
                .tooltip("Connect Output Socket")
                .tooltip_shortcut("K")
                .theme(theme.clone())
                .density(density),
        );

    let badge_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(Badge::new("Neutral").theme(theme.clone()).density(density))
        .child(
            Badge::new("Success")
                .icon("check")
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("Warning")
                .icon("alert-triangle")
                .color(theme.status.warning)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("Working…")
                .icon("loader")
                .icon_spin(true)
                .color(theme.accent)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("Driven")
                .icon("link")
                .color(theme.node.driven_fg)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    let snackbar_preview = div().max_w(px(460.0)).child(
        Snackbar::new(SnackbarKind::Info, "Saved workspace snapshot")
            .action("Undo", bind0(cx, |_, _, _| {}))
            .theme(theme.clone())
            .density(density),
    );

    let progress_preview = div().w(px(280.0)).child(
        ProgressBar::new(app.state.ctrl_progress)
            .label("Linked to Opacity Slider")
            .theme(theme.clone())
            .density(density),
    );

    let modal_preview = Modal::new("Confirm Action")
        .subtitle("Modal shell preview")
        .width(px(360.0))
        .child(
            Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(format!("Confirmed {}×", app.state.modal_demo_count))
                        .sm()
                        .secondary()
                        .theme(theme.clone()),
                ),
        )
        .action(
            Button::new("Cancel")
                .id("wg-modal-cancel")
                .compact()
                .theme(theme.clone())
                .density(density),
        )
        .action(
            Button::new("Apply")
                .id("wg-modal-apply")
                .compact()
                .primary()
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.modal_demo_count += 1;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .theme(theme.clone())
        .density(density);

    let primitives_rows = vec![
        widget_row(StoryId::Frame, app, cx, frame_preview),
        widget_row(StoryId::Layout, app, cx, layout_preview),
        widget_row(StoryId::Text, app, cx, text_preview),
        widget_row(StoryId::Icon, app, cx, icon_preview),
        widget_row(StoryId::Button, app, cx, button_preview),
        widget_row(StoryId::ToggleButton, app, cx, toggle_btn_preview),
        widget_row(StoryId::SegmentedControl, app, cx, seg_preview),
        widget_row(StoryId::Switch, app, cx, switch_preview),
        widget_row(StoryId::Checkbox, app, cx, checkbox_preview),
        widget_row(StoryId::Slider, app, cx, slider_preview),
        widget_row(StoryId::NumberInput, app, cx, number_preview),
        widget_row(StoryId::VectorInput, app, cx, vector_preview),
        widget_row(StoryId::TextInput, app, cx, text_input_preview),
        widget_row(StoryId::Dropdown, app, cx, dropdown_preview),
        widget_row(StoryId::Combobox, app, cx, combobox_preview),
        widget_row(StoryId::ColorPicker, app, cx, color_picker_preview),
        widget_row(StoryId::Popover, app, cx, popover_preview),
        widget_row(StoryId::Submenu, app, cx, submenu_preview),
        widget_row(StoryId::Tooltip, app, cx, tooltip_preview),
        widget_row(StoryId::Badge, app, cx, badge_preview),
        widget_row(StoryId::Snackbar, app, cx, snackbar_preview),
        widget_row(StoryId::ProgressBar, app, cx, progress_preview),
        widget_row(StoryId::Modal, app, cx, modal_preview),
    ];

    // 2. gpui-duckx-desktop rows
    let titlebar_preview = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::small()
                .overflow_hidden()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    WindowTitleBar::new("Duckx Canvas")
                        .subtitle("Unsaved preview")
                        .dirty(app.state.titlebar_dirty)
                        .interactive_window_controls(false)
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let dock_preview = Row::new()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            ToolDock::standard(app.state.island_dock_tool.clone())
                .max_height(px(240.0))
                .on_select(bind(cx, |this, tool, _, cx| {
                    this.state.island_last_action = SharedString::from(format!("Tool: {tool}"));
                    this.state.island_dock_tool = tool;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Column::new()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Badge::new(format!("Active tool: {}", app.state.island_dock_tool))
                        .icon("tool")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new("Open Full ToolDock →")
                        .id("wg-goto-dock")
                        .compact()
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.active_story = StoryId::ToolDock;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let mut obj_props = app.state.island_object_bar.clone();
    if app.state.island_fill_driven || drv {
        obj_props.fill_driven_by = Some("Source.color".into());
    }
    let obj_bar_preview = ObjectBar::new(obj_props)
        .id("wg-objbar-scroll")
        .on_toggle_fill_picker(bind0(cx, |this, _, cx| {
            let next = !this.state.island_object_bar.fill_picker_open;
            this.state.island_object_bar.fill_picker_open = next;
            if next {
                this.state.island_object_bar.stroke_picker_open = false;
            }
            cx.notify();
        }))
        .on_close_fill_picker(bind0(cx, |this, _, cx| {
            if this.state.island_object_bar.fill_picker_open {
                this.state.island_object_bar.fill_picker_open = false;
                cx.notify();
            }
        }))
        .on_fill_change(bind(cx, |this, c, _, cx| {
            this.state.island_object_bar.fill = c;
            cx.notify();
        }))
        .on_toggle_stroke_picker(bind0(cx, |this, _, cx| {
            let next = !this.state.island_object_bar.stroke_picker_open;
            this.state.island_object_bar.stroke_picker_open = next;
            if next {
                this.state.island_object_bar.fill_picker_open = false;
            }
            cx.notify();
        }))
        .on_close_stroke_picker(bind0(cx, |this, _, cx| {
            if this.state.island_object_bar.stroke_picker_open {
                this.state.island_object_bar.stroke_picker_open = false;
                cx.notify();
            }
        }))
        .on_stroke_change(bind(cx, |this, c, _, cx| {
            this.state.island_object_bar.stroke = c;
            cx.notify();
        }))
        .on_stroke_width(bind(cx, |this, w, _, cx| {
            this.state.island_object_bar.stroke_width = w;
            cx.notify();
        }))
        .on_corner_radius(bind(cx, |this, r: f32, _, cx| {
            this.state.island_object_bar.corner_radius = r.round();
            cx.notify();
        }))
        .on_opacity(bind(cx, |this, o, _, cx| {
            this.state.island_object_bar.opacity = o;
            cx.notify();
        }))
        .on_connect_output(bind0(cx, |this, _, cx| {
            this.state.island_wire_dashed = !this.state.island_wire_dashed;
            this.state.island_last_action = "Connect Output armed".into();
            cx.notify();
        }))
        .on_duplicate(bind0(cx, |this, _, cx| {
            this.state.island_last_action = "Duplicated object".into();
            cx.notify();
        }))
        .on_delete(bind0(cx, |this, _, cx| {
            this.state.island_last_action = "Deleted object".into();
            cx.notify();
        }))
        .on_zoom_reset(bind0(cx, |this, _, cx| {
            this.state.island_object_bar.zoom = Some(1.0);
            this.state.island_last_action = "Zoom reset to 100%".into();
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let ctx_preview = Row::new()
        .align_center(false)
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            ContextMenu::sample_object_menu()
                .open_submenu(app.state.island_open_submenu.clone())
                .on_submenu_change(bind(cx, |this, sub: Option<SharedString>, _, cx| {
                    if this.state.island_open_submenu != sub {
                        this.state.island_open_submenu = sub;
                        cx.notify();
                    }
                }))
                .on_select(bind(cx, |this, action: SharedString, _, cx| {
                    this.state.island_open_submenu = None;
                    this.state.island_last_action = SharedString::from(format!("Menu: {action}"));
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(app.state.island_last_action.clone())
                .icon("info-circle")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    let handle_top = px(layout::ROTATION_HANDLE_OFFSET + layout::SELECTION_HANDLE);
    let handle_edge = px(layout::SELECTION_HANDLE);
    let selection_preview = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            div().pt(handle_top).pb(handle_edge).px(handle_edge).child(
                SelectionOverlay::new(px(120.0), px(64.0))
                    .show_rotation_handle(app.state.selection_show_rotate)
                    .corner_radius(10.0)
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .child(
            Column::new()
                .gap_medium()
                .theme(theme.clone())
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            CanvasHandle::anchor(false)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(Text::new("[]").xs().mono().muted().theme(theme.clone())),
                )
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            CanvasHandle::anchor(true)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(Text::new("■").xs().mono().muted().theme(theme.clone())),
                ),
        )
        .child(
            div().pt(handle_top).pb(handle_edge).px(handle_edge).child(
                SelectionMarquee::new(px(120.0), px(64.0))
                    .theme(theme.clone())
                    .density(density),
            ),
        );

    let out_sockets = vec![
        SocketDefUi::output("color", "Accent Color", SocketTypeUi::Color)
            .connected(app.state.island_source_socket.as_ref() == "color"),
        SocketDefUi::output("text", "Label Text", SocketTypeUi::Text)
            .connected(app.state.island_source_socket.as_ref() == "text"),
        SocketDefUi::output("radius", "Corner Radius", SocketTypeUi::Number)
            .connected(app.state.island_source_socket.as_ref() == "radius"),
        SocketDefUi::output("style", "Card Style", SocketTypeUi::Style)
            .connected(app.state.island_source_socket.as_ref() == "style"),
    ];

    let nodes_preview = Row::new()
        .align_center(false)
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            div().pr(px(theme.node.socket_stack.width * 0.5)).child(
                div()
                    .relative()
                    .child(
                        SocketPicker::new("wg-sock-out", out_sockets.clone())
                            .selected_key(Some(app.state.island_source_socket.clone()))
                            .on_pick(bind(cx, |this, key: SharedString, _, cx| {
                                this.state.island_source_socket = key;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        NodeSocketOverlay::attached("wg-sock-out-overlay", out_sockets)
                            .theme(theme.clone())
                            .density(density),
                    ),
            ),
        )
        .child(
            NodeCard::new("wg-node-card", "Blur Node")
                .subtitle("Filter")
                .icon("cube")
                .width(px(228.0))
                .sockets(vec![
                    SocketDefUi::input("radius", "Radius", SocketTypeUi::Number).connected(drv),
                    SocketDefUi::output("image", "Image", SocketTypeUi::Image).connected(true),
                ])
                .driven_source("radius", "Slider.Out")
                .child(
                    NodeField::int("radius", app.state.ex_node_count, 0..=64)
                        .label("Radius")
                        .unit("px")
                        .on_change(bind(cx, |this, v, _, cx| {
                            this.state.ex_node_count = v;
                            cx.notify();
                        })),
                )
                .child(
                    NodeField::bool("clamp", app.state.ex_node_bool_switch)
                        .label("Clamp Edge")
                        .on_change(bind(cx, |this, v, _, cx| {
                            this.state.ex_node_bool_switch = v;
                            cx.notify();
                        })),
                )
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Column::new()
                .gap_large()
                .theme(theme.clone())
                .child(
                    DrivenBadge::new(format!("fill ← {}", app.state.island_source_socket))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new("Open NodeCard & Wire →")
                        .id("wg-goto-nodes")
                        .compact()
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.active_story = StoryId::Nodes;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let theme_editor_preview = {
        let mut quick_row = Row::new().wrap().gap_small().theme(theme.clone());
        for entry in app.state.catalog.entries().iter().take(5) {
            let active = entry.id == app.state.active_theme_id;
            let id: SharedString = entry.id.clone().into();
            let mut b = Button::new(entry.name.clone())
                .id(SharedString::from(format!("wg-te-{}", entry.id)))
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, w, cx| {
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SelectTheme(id.clone()),
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density);
            if entry.is_read_only() {
                b = b.icon("lock");
            }
            quick_row = quick_row.child(b);
        }

        let sw = theme.swatches();
        let mut swatch_strip = Row::new().gap_small().theme(theme.clone());
        for c in sw.as_array() {
            swatch_strip = swatch_strip.child(
                div()
                    .w(px(sizes.icon_small))
                    .h(px(sizes.icon_small))
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(c))
                    .border_1()
                    .border_color(to_hsla(theme.border)),
            );
        }

        Column::new()
            .fill()
            .gap_medium()
            .theme(theme.clone())
            .child(
                Row::new()
                    .wrap()
                    .gap_medium()
                    .theme(theme.clone())
                    .child(
                        Badge::new(format!(
                            "{} ({})",
                            theme.name,
                            if app.state.active_is_read_only() {
                                "Built-in"
                            } else {
                                "User"
                            }
                        ))
                        .icon("palette")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                    )
                    .child(swatch_strip)
                    .child(
                        Button::new("Open ThemeEditor →")
                            .id("wg-goto-theme-editor")
                            .compact()
                            .primary()
                            .on_click(bind0(cx, |this, _, cx| {
                                this.state.active_story = StoryId::ThemeEditor;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .child(quick_row)
    };

    let settings_preview = div()
        .id("wg-settings-scroll")
        .w_full()
        .overflow_x_scroll()
        .pb(px(theme.frame.medium.padding))
        .child(
            SettingsModal::new(app.state.settings_modal_props())
                .on_tab(bind(cx, |this, tab, _, cx| {
                    this.state.settings_props.active_tab = tab;
                    cx.notify();
                }))
                .on_toggle_grid(bind(cx, |this, on, _, cx| {
                    this.state.settings_props.show_grid = on;
                    cx.notify();
                }))
                .on_grid_style(bind(cx, |this, style, _, cx| {
                    this.state.settings_props.grid_style = style;
                    cx.notify();
                }))
                .on_toggle_snap(bind(cx, |this, on, _, cx| {
                    this.state.settings_props.snap_to_grid = on;
                    cx.notify();
                }))
                .on_bento_gap(bind(cx, |this, v: f32, _, cx| {
                    this.state.settings_props.bento_gap = v.round();
                    cx.notify();
                }))
                .on_theme_event(bind(cx, |this, ev, w, cx| {
                    this.handle_theme_editor_event(ev, w, cx);
                }))
                .on_ai_provider_event(bind(cx, |this, ev, w, cx| {
                    this.handle_ai_provider_event(ev, w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        );

    let assets_preview = if app.state.assets_open {
        AssetsPanel::new(app.state.assets_tab)
            .height(px(320.0))
            .on_tab(bind(cx, |this, tab, _, cx| {
                this.state.assets_tab = tab;
                cx.notify();
            }))
            .on_close(bind0(cx, |this, _, cx| {
                this.state.assets_open = false;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density)
            .into_any_element()
    } else {
        div()
            .h(px(320.0))
            .flex()
            .items_center()
            .justify_end()
            .child(
                gpui_duckx::AssetsReopenButton::new()
                    .on_click(bind0(cx, |this, _, cx| {
                        this.state.assets_open = true;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            )
            .into_any_element()
    };

    let find_preview = FindModal::new(app.state.find_query.clone(), app.state.find_match_ix, 12)
        .focus_handle(app.state.find_focus.clone())
        .on_query(bind(cx, |this, q, _, cx| {
            this.state.find_query = q;
            cx.notify();
        }))
        .on_prev(bind0(cx, |this, _, cx| {
            this.state.find_match_ix = if this.state.find_match_ix <= 1 {
                12
            } else {
                this.state.find_match_ix - 1
            };
            cx.notify();
        }))
        .on_next(bind0(cx, |this, _, cx| {
            this.state.find_match_ix = (this.state.find_match_ix % 12) + 1;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let update_preview = gpui_duckx::UpdateModal::new("0.3.2", "0.4.0", "- Theme WCAG AA pass")
        .backdrop(false)
        .notes_height(px(72.0))
        .width(px(360.0))
        .on_update(bind0(cx, |this, _, cx| {
            this.state.active_story = StoryId::UpdateModal;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let process_preview = div().w_full().flex().justify_end().child(
        gpui_duckx::ProcessManager::new(vec![
            gpui_duckx::ProcessItem::new("wg-pm", "Indexing workspace fonts")
                .icon("typography")
                .progress(Some(0.72))
                .status(gpui_duckx::ProcessStatus::Running)
                .cancellable(true),
        ])
        .expanded(true)
        .theme(theme.clone())
        .density(density),
    );

    let desktop_rows = vec![
        widget_row(StoryId::WindowTitleBar, app, cx, titlebar_preview),
        widget_row(StoryId::ToolDock, app, cx, dock_preview),
        widget_row(StoryId::ObjectBar, app, cx, obj_bar_preview),
        widget_row(StoryId::ContextMenu, app, cx, ctx_preview),
        widget_row(StoryId::Selection, app, cx, selection_preview),
        widget_row(StoryId::CanvasWorkspace, app, cx, canvas_preview(app)),
        widget_row(StoryId::Nodes, app, cx, nodes_preview),
        widget_row(StoryId::ThemeEditor, app, cx, theme_editor_preview),
        widget_row(StoryId::SettingsModal, app, cx, settings_preview),
        widget_row(StoryId::AssetsPanel, app, cx, assets_preview),
        widget_row(StoryId::FindModal, app, cx, find_preview),
        widget_row(StoryId::UpdateModal, app, cx, update_preview),
        widget_row(StoryId::ProcessManager, app, cx, process_preview),
        widget_row(StoryId::CanvasCards, app, cx, canvas_preview(app)),
    ];

    vec![
        banner,
        table_card(
            "Primitives — gpui-duckx-primitives",
            "20 reusable base components",
            primitives_rows,
            app,
        ),
        table_card(
            "Desktop Chrome & Islands — gpui-duckx-desktop",
            "14 floating islands, overlays, modals & canvas cards",
            desktop_rows,
            app,
        ),
    ]
}

fn canvas_preview(app: &StoryApp) -> impl IntoElement {
    let theme = &app.state.theme;
    let copy_files_card = gpui_duckx::CanvasCopyFiles {
        label: "Copy Files 1".into(),
        from_summary_status: Some(gpui_duckx::CanvasCopyFilesSummaryStatus::New),
        status_filter: None,
        status_counts: (2, 1, 0),
        has_any_selected: true,
        scanning: false,
        editing_label: false,
        zoom: 1.0,
        scroll_y: 0.0,
        entries: std::sync::Arc::new(vec![
            gpui_duckx::CanvasCopyFilesPreviewEntry {
                path: "src".into(),
                name: "src".into(),
                depth: 0,
                is_dir: true,
                expanded: true,
                status: gpui_duckx::CanvasCopyFilesStatus::Modified,
            },
            gpui_duckx::CanvasCopyFilesPreviewEntry {
                path: "src/main.rs".into(),
                name: "main.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
                status: gpui_duckx::CanvasCopyFilesStatus::Modified,
            },
            gpui_duckx::CanvasCopyFilesPreviewEntry {
                path: "src/sync.rs".into(),
                name: "sync.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
                status: gpui_duckx::CanvasCopyFilesStatus::NewInFrom,
            },
        ]),
        header_height: 36.0,
        row_height: 22.0,
        row_gap: 4.0,
        body_padding: 8.0,
        filter_row_height: 24.0,
        filter_row_gap: 6.0,
        scrollbar_width: 6.0,
        scrollbar_gap: 4.0,
        open_button_size: 24.0,
        label_font_size: 13.0,
        section_font_size: 11.0,
        icon_size: 14.0,
        corner_radius: 10.0,
    };
    div().w_full().h(px(200.0)).child(
        CanvasStage::new(vec![
            CanvasShape {
                id: "preview".into(),
                origin: point(px(24.0), px(48.0)),
                size: size(px(120.0), px(72.0)),
                rotation_degrees: 0.0,
                corner_radius: px(theme.frame.radius_min),
                fill: theme.accent,
                stroke: Color::TRANSPARENT,
                stroke_width: px(0.0),
                stroke_dashed: false,
                dash_length: px(0.0),
                dash_gap: px(0.0),
                image: None,
                image_frame_index: 0,
                image_edge_pad: 0,
                color_palette: None,
                opacity: 1.0,
                loading: None,
                label: None,
                outline: None,
                strokes: Vec::new(),
                line: None,
                hit_mask: None,
                document: None,
                todo: None,
                scheduled_tasks: None,
                copy_files: None,
                ascii_artboard: None,
                comic_grid: None,
                shadow: false,
                flow: None,
                clip_masks: Vec::new(),
            },
            CanvasShape {
                id: "copy-files-preview".into(),
                origin: point(px(176.0), px(16.0)),
                size: size(px(240.0), px(168.0)),
                rotation_degrees: 0.0,
                corner_radius: px(10.0),
                fill: Color::TRANSPARENT,
                stroke: Color::TRANSPARENT,
                stroke_width: px(0.0),
                stroke_dashed: false,
                dash_length: px(0.0),
                dash_gap: px(0.0),
                image: None,
                image_frame_index: 0,
                image_edge_pad: 0,
                color_palette: None,
                opacity: 1.0,
                loading: None,
                label: None,
                outline: None,
                strokes: Vec::new(),
                line: None,
                hit_mask: None,
                document: None,
                todo: None,
                scheduled_tasks: None,
                copy_files: Some(copy_files_card),
                ascii_artboard: None,
                comic_grid: None,
                shadow: false,
                flow: None,
                clip_masks: Vec::new(),
            },
        ])
        .theme(theme.clone())
        .density(app.state.effective_density()),
    )
}
