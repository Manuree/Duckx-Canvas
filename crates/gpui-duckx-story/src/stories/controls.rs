//! Dedicated stories for `gpui-duckx-primitives` input & feedback components:
//! `ToggleButton`, `SegmentedControl`, `Switch`, `Slider`, `NumberInput`, `TextInput`,
//! `Dropdown`, `Combobox`, `ColorPicker`, `Tooltip`, `Badge`, `Snackbar`, `ProgressBar`, `Modal`.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, px, size,
};
use gpui_duckx::{
    Badge, Button, Checkbox, Color, ColorFill, ColorPicker, Column, Combobox, Divider, Dropdown,
    DropdownItem, DropdownOption, FillPreview, Frame, FrameTier, GradientStop, InteractionState,
    LinearGradient, Modal, ModalGeometry, NumberInput, ObjectBar, ObjectBarItem, Popover,
    PopoverPlacement, ProgressBar, Row, SegmentedControl, SegmentedOption, Slider, Snackbar,
    SnackbarKind, Submenu, SubmenuItem, SurfaceKind, Switch, Text, TextInput, ToggleButton,
    Tooltip, TooltipPlacement, VectorInput, VectorOrientation, to_hsla,
};

use crate::state::{FloatingOverlayKind, StoryId, StoryState};
use crate::stories::{bind, bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

const INPUT_STATES: [InteractionState; 5] = [
    InteractionState::Idle,
    InteractionState::Hover,
    InteractionState::Active,
    InteractionState::Disabled,
    InteractionState::Driven,
];

pub fn render_toggle_button(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;

    let interactive = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            ToggleButton::new("live-toggle-btn", "Snap to Guides", app.state.ctrl_toggle)
                .icon("bolt")
                .disabled(dis)
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_toggle = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(if app.state.ctrl_toggle {
                "State: Selected"
            } else {
                "State: Unselected"
            })
            .filled(app.state.ctrl_toggle)
            .theme(theme.clone())
            .density(density),
        );

    let variants = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            ToggleButton::new("tb-var-off", "Off (Idle)", false)
                .icon("square")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ToggleButton::new("tb-var-on", "On (Selected)", true)
                .icon("check")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ToggleButton::new("tb-var-nolbl", "Text Only", true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ToggleButton::new("tb-var-dis", "Disabled", false)
                .icon("lock")
                .disabled(true)
                .theme(theme.clone())
                .density(density),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        ToggleButton::new(
                            SharedString::from(format!("mat-tb-{}", st.label())),
                            "Pin",
                            false,
                        )
                        .icon("pin")
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::ToggleButton, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Click to toggle selected state",
            theme,
            density,
            interactive,
        ),
        section_card_controls(
            "Variants & States",
            "Idle · Selected · Text-only · Disabled",
            theme,
            density,
            variants,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_segmented_control(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;

    let horizontal = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    SegmentedControl::new(
                        "live-seg-h",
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
                    .density(density),
                )
                .child(
                    Frame::medium()
                        .transparent()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Badge::new(format!("Selected index: {}", app.state.ctrl_seg_h))
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .child(
            SegmentedControl::new(
                "seg-h-disabled",
                vec![
                    SegmentedOption::new("Auto"),
                    SegmentedOption::new("Fixed"),
                    SegmentedOption::new("Fill"),
                ],
                1,
            )
            .disabled(true)
            .theme(theme.clone())
            .density(density),
        );

    let vertical = Row::new()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            SegmentedControl::new(
                "live-seg-v",
                vec![
                    SegmentedOption::new("Top"),
                    SegmentedOption::new("Middle"),
                    SegmentedOption::new("Bottom"),
                ],
                app.state.ctrl_seg_v,
            )
            .vertical()
            .disabled(dis)
            .on_select(bind(cx, |this, ix, _, cx| {
                this.state.ctrl_seg_v = ix;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        )
        .child(
            Frame::medium()
                .transparent()
                .theme(theme.clone())
                .density(density)
                .child(
                    Badge::new(format!("Vertical index: {}", app.state.ctrl_seg_v))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        SegmentedControl::new(
                            SharedString::from(format!("mat-seg-{}", st.label())),
                            vec![SegmentedOption::new("A"), SegmentedOption::new("B")],
                            0,
                        )
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::SegmentedControl, app, cx),
        section_card(
            "Horizontal SegmentedControl",
            "Medium Frame track wrapping Small Frame items + disabled sample",
            theme,
            density,
            horizontal,
        ),
        section_card(
            "Vertical SegmentedControl",
            "Use .vertical() for stacked alignment / placement controls",
            theme,
            density,
            vertical,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_switch(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let interactive = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Switch::new("live-switch", app.state.ctrl_switch)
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
                .density(density),
        )
        .child(
            Switch::new("live-switch-nolbl", !app.state.ctrl_switch)
                .disabled(dis)
                .driven(drv)
                .on_toggle(bind(cx, |this, v: bool, _, cx| {
                    this.state.ctrl_switch = !v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        Switch::new(SharedString::from(format!("mat-sw-{}", st.label())), false)
                            .force_state(Some(st))
                            .theme(theme.clone())
                            .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::Switch, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Click with or without label; supports .disabled() and .driven()",
            theme,
            density,
            interactive,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_checkbox(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let interactive = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Checkbox::new("live-checkbox", app.state.ctrl_checkbox)
                .label(if app.state.ctrl_checkbox {
                    "Preserve Aspect"
                } else {
                    "Free Resize"
                })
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
            Checkbox::new("live-checkbox-nolbl", !app.state.ctrl_checkbox)
                .disabled(dis)
                .driven(drv)
                .on_toggle(bind(cx, |this, v: bool, _, cx| {
                    this.state.ctrl_checkbox = !v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("live-checkbox-indet", app.state.ctrl_checkbox_indeterminate)
                .label("Indeterminate")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_checkbox_indeterminate = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        Checkbox::new(SharedString::from(format!("mat-ck-{}", st.label())), false)
                            .force_state(Some(st))
                            .theme(theme.clone())
                            .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::Checkbox, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Supports checked, unchecked, indeterminate, .disabled(), and .driven()",
            theme,
            density,
            interactive,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_slider(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let interactive = Row::new()
        .wrap()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            div().w(px(280.0)).child(
                Slider::new("live-slider-op", app.state.ctrl_slider, 0.0..=1.0)
                    .label("Opacity (scrub me)")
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
            ),
        )
        .child(
            div().w(px(280.0)).child(
                Slider::new("live-slider-px", app.state.ctrl_number, 0.0..=100.0)
                    .label("Corner Radius")
                    .unit("px")
                    .precision(0)
                    .disabled(dis)
                    .driven(drv)
                    .on_change(bind(cx, |this, v: f32, _, cx| {
                        this.state.ctrl_number = v.round();
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .child(
            div().w(px(280.0)).child(
                Slider::new("live-slider-hue", app.state.ctrl_hue, 0.0..=360.0)
                    .label("Hue")
                    .unit("°")
                    .precision(0)
                    .track_gradient(vec![
                        Color::rgb8(230, 56, 56),
                        Color::rgb8(235, 200, 52),
                        Color::rgb8(64, 204, 88),
                        Color::rgb8(54, 188, 224),
                        Color::rgb8(72, 92, 232),
                        Color::rgb8(216, 68, 210),
                        Color::rgb8(230, 56, 56),
                    ])
                    .disabled(dis)
                    .driven(drv)
                    .on_change(bind(cx, |this, v: f32, _, cx| {
                        this.state.ctrl_hue = v.round();
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            ),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        Slider::new(
                            SharedString::from(format!("mat-sl-{}", st.label())),
                            0.62,
                            0.0..=1.0,
                        )
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::Slider, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Click or drag along the track; linked with ProgressBar and NumberInput",
            theme,
            density,
            interactive,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_number_input(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;
    let show_steppers = app.state.ctrl_num_show_steppers;
    let show_label = app.state.ctrl_num_show_label;
    let show_tooltip = app.state.ctrl_num_show_tooltip;

    let toggles = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Switch::new("num-toggle-steppers", show_steppers)
                .label("Steppers (- / +)")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_num_show_steppers = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("num-toggle-label", show_label)
                .label("Inline Label")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_num_show_label = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("num-toggle-tooltip", show_tooltip)
                .label("Hover Tooltip")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ctrl_num_show_tooltip = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let mut num_r = NumberInput::new("live-num-r", app.state.ctrl_number, 0.0..=100.0)
        .label("R")
        .unit("px")
        .step(1.0)
        .precision(0)
        .show_label(show_label)
        .show_steppers(show_steppers)
        .width(px(148.0))
        .disabled(dis)
        .driven(drv)
        .on_change(bind(cx, |this, v: f32, _, cx| {
            this.state.ctrl_number = v.round();
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);
    if show_tooltip {
        num_r = num_r
            .tooltip("Corner Radius")
            .tooltip_description("Drag or 2× click");
    }

    let mut num_stroke = NumberInput::new(
        "live-num-stroke",
        app.state.island_object_bar.stroke_width,
        0.0..=32.0,
    )
    .label("W")
    .unit("px")
    .step(0.5)
    .precision(1)
    .show_label(show_label)
    .show_steppers(show_steppers)
    .width(px(148.0))
    .disabled(dis)
    .driven(drv)
    .on_change(bind(cx, |this, v, _, cx| {
        this.state.island_object_bar.stroke_width = v;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);
    if show_tooltip {
        num_stroke = num_stroke
            .tooltip("Stroke Width")
            .tooltip_description("0–32 px");
    }

    let interactive = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(toggles)
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(num_r)
                .child(num_stroke),
        );

    let variant_card = |title: &'static str, input: NumberInput| {
        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(title)
                    .xs()
                    .semibold()
                    .muted()
                    .theme(theme.clone()),
            )
            .child(input)
    };

    let variants = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(variant_card(
            "Full (Default)",
            NumberInput::new("live-num-var-full", app.state.ctrl_number, 0.0..=100.0)
                .label("R")
                .unit("px")
                .step(1.0)
                .precision(0)
                .width(px(148.0))
                .tooltip("Corner Radius")
                .disabled(dis)
                .driven(drv)
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.ctrl_number = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        ))
        .child(variant_card(
            "No Steppers + Label",
            NumberInput::new("live-num-var-no-step", app.state.ctrl_number, 0.0..=100.0)
                .label("R")
                .unit("px")
                .step(1.0)
                .precision(0)
                .show_steppers(false)
                .width(px(96.0))
                .tooltip("Corner Radius")
                .disabled(dis)
                .driven(drv)
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.ctrl_number = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        ))
        .child(variant_card(
            "Field Only + Tooltip",
            NumberInput::new("live-num-var-bare", app.state.ctrl_number, 0.0..=100.0)
                .label("R")
                .show_label(false)
                .show_steppers(false)
                .unit("px")
                .step(1.0)
                .precision(0)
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
        ))
        .child(variant_card(
            "Compact Field Only",
            NumberInput::new(
                "live-num-var-compact",
                app.state.island_object_bar.stroke_width,
                0.0..=32.0,
            )
            .compact()
            .show_steppers(false)
            .unit("px")
            .step(0.5)
            .precision(1)
            .width(px(76.0))
            .tooltip("Stroke Width")
            .tooltip_description("0–32 px")
            .disabled(dis)
            .driven(drv)
            .on_change(bind(cx, |this, v, _, cx| {
                this.state.island_object_bar.stroke_width = v;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        ));

    let mut matrix = Row::new().wrap().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(st.label())
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    NumberInput::new(
                        SharedString::from(format!("mat-num-{}", st.label())),
                        18.0,
                        0.0..=100.0,
                    )
                    .width(px(120.0))
                    .force_state(Some(st))
                    .theme(theme.clone())
                    .density(density),
                ),
        );
    }

    vec![
        component_header_card(StoryId::NumberInput, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Toggle steppers, inline label & hover tooltip — drag left/right to scrub or double-click to type",
            theme,
            density,
            interactive,
        ),
        section_card(
            "Display Variants",
            "Full stepper field · Label without steppers · Bare field + hover tooltip · Compact field",
            theme,
            density,
            variants,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_vector_input(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let interactive = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Column::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Vec2 (W / H · Ratio Lock + Axis Colors)")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    VectorInput::vec2("live-vec2", app.state.ctrl_vec2, 0.0..=2000.0)
                        .axes(["W", "H"])
                        .show_axis_colors(true)
                        .unit("px")
                        .step(1.0)
                        .precision(0)
                        .linkable(true)
                        .linked(app.state.ctrl_vec2_linked)
                        .width(px(320.0))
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
                        .density(density),
                ),
        )
        .child(
            Column::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Vec3 (X / Y / Z · Horizontal) & IVec2 (Integer Grid)")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Row::new()
                        .wrap()
                        .gap_large()
                        .theme(theme.clone())
                        .child(
                            VectorInput::vec3("live-vec3", app.state.ctrl_vec3, -10.0..=10.0)
                                .show_axis_colors(true)
                                .step(0.05)
                                .precision(2)
                                .width(px(320.0))
                                .disabled(dis)
                                .driven(drv)
                                .on_change_vec3(bind(cx, |this, v, _, cx| {
                                    this.state.ctrl_vec3 = v;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            VectorInput::ivec2("live-ivec2", app.state.ctrl_ivec2, 1..=128)
                                .axes(["Col", "Row"])
                                .compact()
                                .width(px(220.0))
                                .disabled(dis)
                                .driven(drv)
                                .on_change_ivec2(bind(cx, |this, v, _, cx| {
                                    this.state.ctrl_ivec2 = v;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .child(
            Row::new()
                .wrap()
                .align_center(false)
                .gap_large()
                .theme(theme.clone())
                .child(
                    Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            Text::new("Vertical Orientation (Compact Vec2)")
                                .xs()
                                .semibold()
                                .muted()
                                .theme(theme.clone()),
                        )
                        .child(
                            VectorInput::vec2("live-vec2-vert", app.state.ctrl_vec2, 0.0..=2000.0)
                                .orientation(VectorOrientation::Vertical)
                                .compact()
                                .width(px(180.0))
                                .disabled(dis)
                                .driven(drv)
                                .on_change_vec2(bind(cx, |this, v, _, cx| {
                                    this.state.ctrl_vec2 = v;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(
                    Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            Text::new("Vec4 (X / Y / Z / W · Axis Colors)")
                                .xs()
                                .semibold()
                                .muted()
                                .theme(theme.clone()),
                        )
                        .child(
                            VectorInput::vec4("live-vec4", app.state.ctrl_vec4, 0.0..=1.0)
                                .show_axis_colors(true)
                                .compact()
                                .step(0.05)
                                .precision(2)
                                .width(px(180.0))
                                .disabled(dis)
                                .driven(drv)
                                .on_change_vec4(bind(cx, |this, v, _, cx| {
                                    this.state.ctrl_vec4 = v;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        );

    let mut matrix = Row::new().wrap().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(st.label())
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    VectorInput::vec2(
                        SharedString::from(format!("mat-vec-{}", st.label())),
                        [12.0, 24.0],
                        0.0..=100.0,
                    )
                    .compact()
                    .width(px(176.0))
                    .force_state(Some(st))
                    .theme(theme.clone())
                    .density(density),
                ),
        );
    }

    vec![
        component_header_card(StoryId::VectorInput, app, cx),
        section_card_controls(
            "Interactive Playground",
            "Composes NumberInput axes with proportional ratio lock, integer mode, and horizontal/vertical layout",
            theme,
            density,
            interactive,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_text_input(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let interactive = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    div().w(px(300.0)).child(
                        TextInput::new("live-text", app.state.ctrl_text.clone())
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
                    Badge::new(format!("Length: {} chars", app.state.ctrl_text.len()))
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    div().w(px(300.0)).child(
                        TextInput::new("live-text-plain", app.state.ctrl_text_plain.clone())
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
                )
                .child(
                    Badge::new(format!("Length: {} chars", app.state.ctrl_text_plain.len()))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        TextInput::new(
                            SharedString::from(format!("mat-txt-{}", st.label())),
                            st.label(),
                        )
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::TextInput, app, cx),
        section_card_controls(
            "Interactive Playground",
            "With icon and without icon — focus to type, paste with Ctrl+V, or clear with ×",
            theme,
            density,
            interactive,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Focused (Active) · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_dropdown(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let blend_options = vec![
        DropdownOption::new("normal", "Normal").icon("circle"),
        DropdownOption::new("multiply", "Multiply").icon("blend-mode"),
        DropdownOption::new("screen", "Screen").icon("sparkles"),
        DropdownOption::new("overlay", "Overlay").icon("layers-subtract"),
        DropdownOption::new("darken", "Darken").icon("square"),
        DropdownOption::new("lighten", "Lighten").icon("star"),
        DropdownOption::new("difference", "Difference")
            .icon("bolt")
            .disabled(true),
    ];

    let model_items = vec![
        DropdownItem::group("Local Providers"),
        DropdownItem::Option(
            DropdownOption::new("ollama-llama3", "Llama 3.2 (Local)")
                .icon("cpu")
                .description("Runs offline via Ollama")
                .trailing("8B")
                .color_dot(theme.status.success),
        ),
        DropdownItem::Option(
            DropdownOption::new("lmstudio-qwen", "Qwen 2.5 Coder")
                .icon("code")
                .description("LM Studio local endpoint")
                .trailing("14B")
                .color_dot(theme.status.info),
        ),
        DropdownItem::separator(),
        DropdownItem::group("Cloud Providers"),
        DropdownItem::Option(
            DropdownOption::new("claude-sonnet", "Claude Sonnet")
                .icon("sparkles")
                .description("Balanced speed and reasoning")
                .trailing("Cloud")
                .color_dot(theme.accent),
        ),
        DropdownItem::Option(
            DropdownOption::new("gemini-pro", "Gemini Pro")
                .icon("cloud")
                .description("Multimodal long context")
                .trailing("Cloud")
                .color_dot(theme.status.warning),
        ),
        DropdownItem::Option(
            DropdownOption::new("gpt-legacy", "Legacy Endpoint")
                .icon("cloud")
                .description("Deprecated API key required")
                .disabled(true),
        ),
    ];

    let interactive_section = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Basic Clearable (with Icons)")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(
                            Dropdown::new(
                                "dd-live-blend",
                                blend_options.clone(),
                                app.state.ctrl_dropdown_blend.clone(),
                            )
                            .placeholder("Select blend mode…")
                            .width(px(220.0))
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
                            Badge::new(
                                app.state
                                    .ctrl_dropdown_blend
                                    .clone()
                                    .unwrap_or_else(|| "None".into()),
                            )
                            .mono()
                            .theme(theme.clone())
                            .density(density),
                        ),
                ),
        )
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Groups · Separators · Color Dots · Descriptions")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(
                            Dropdown::from_items(
                                "dd-live-model",
                                model_items,
                                app.state.ctrl_dropdown_model.clone(),
                            )
                            .placeholder("Select AI provider…")
                            .width(px(260.0))
                            .menu_width(px(300.0))
                            .disabled(dis)
                            .driven(drv)
                            .on_select(bind(cx, |this, val, _, cx| {
                                this.state.ctrl_dropdown_model = Some(val);
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                        )
                        .child(
                            Badge::new(
                                app.state
                                    .ctrl_dropdown_model
                                    .clone()
                                    .unwrap_or_else(|| "None".into()),
                            )
                            .mono()
                            .theme(theme.clone())
                            .density(density),
                        ),
                ),
        );

    let font_options = vec![
        DropdownOption::new("Google Sans", "Google Sans")
            .icon("typography")
            .trailing("UI"),
        DropdownOption::new("Kanit", "Kanit")
            .icon("language")
            .trailing("Thai"),
        DropdownOption::new("CaskaydiaMono", "CaskaydiaMono Nerd Font")
            .icon("code")
            .trailing("Mono"),
        DropdownOption::new("Inter", "Inter")
            .icon("typography")
            .trailing("Sans"),
        DropdownOption::new("IBM Plex Sans Thai", "IBM Plex Sans Thai")
            .icon("language")
            .trailing("Thai"),
        DropdownOption::new("JetBrains Mono", "JetBrains Mono")
            .icon("code")
            .trailing("Mono"),
        DropdownOption::new("Sarabun", "Sarabun")
            .icon("file-text")
            .trailing("Thai"),
        DropdownOption::new("Noto Sans", "Noto Sans")
            .icon("language")
            .trailing("Global"),
        DropdownOption::new("Fira Code", "Fira Code")
            .icon("code")
            .trailing("Mono"),
        DropdownOption::new("Prompt", "Prompt")
            .icon("language")
            .trailing("Thai"),
        DropdownOption::new("Source Serif 4", "Source Serif 4")
            .icon("file-text")
            .trailing("Serif"),
        DropdownOption::new("Space Grotesk", "Space Grotesk")
            .icon("typography")
            .trailing("Display"),
        DropdownOption::new("Plus Jakarta Sans", "Plus Jakarta Sans")
            .icon("typography")
            .trailing("Sans"),
        DropdownOption::new("DM Mono", "DM Mono")
            .icon("code")
            .trailing("Mono"),
    ];

    let zoom_options = vec![
        DropdownOption::new("50", "50%"),
        DropdownOption::new("75", "75%"),
        DropdownOption::new("100", "100%"),
        DropdownOption::new("150", "150%"),
        DropdownOption::new("200", "200%"),
    ];

    let search_compact_section = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Searchable Long List (14 items · Scroll + Keyboard)")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Dropdown::new(
                        "dd-live-font",
                        font_options,
                        app.state.ctrl_dropdown_font.clone(),
                    )
                    .placeholder("Choose font family…")
                    .search_placeholder("Filter fonts…")
                    .searchable(true)
                    .clearable(true)
                    .width(px(260.0))
                    .max_menu_height(px(220.0))
                    .disabled(dis)
                    .driven(drv)
                    .on_select(bind(cx, |this, val, _, cx| {
                        this.state.ctrl_dropdown_font = Some(val);
                        cx.notify();
                    }))
                    .on_clear(bind0(cx, |this, _, cx| {
                        this.state.ctrl_dropdown_font = None;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Compact Mode (ObjectBar / Node Field)")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Dropdown::new(
                        "dd-live-zoom",
                        zoom_options,
                        app.state.ctrl_dropdown_zoom.clone(),
                    )
                    .label("Zoom")
                    .compact()
                    .width(px(136.0))
                    .menu_width(px(160.0))
                    .disabled(dis)
                    .driven(drv)
                    .on_select(bind(cx, |this, val, _, cx| {
                        this.state.ctrl_dropdown_zoom = Some(val);
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Controlled Open Override")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(
                            Dropdown::new(
                                "dd-controlled",
                                blend_options,
                                app.state.ctrl_dropdown_blend.clone(),
                            )
                            .width(px(180.0))
                            .open(app.state.ctrl_dropdown_controlled_open)
                            .disabled(dis)
                            .driven(drv)
                            .on_open_change(bind(cx, |this, next_open, _, cx| {
                                this.state.ctrl_dropdown_controlled_open = next_open;
                                cx.notify();
                            }))
                            .on_select(bind(cx, |this, val, _, cx| {
                                this.state.ctrl_dropdown_blend = Some(val);
                                this.state.ctrl_dropdown_controlled_open = false;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                        )
                        .child(
                            Button::new(if app.state.ctrl_dropdown_controlled_open {
                                "Close"
                            } else {
                                "Open"
                            })
                            .id("dd-controlled-toggle")
                            .compact()
                            .icon("selector")
                            .selected(app.state.ctrl_dropdown_controlled_open)
                            .on_click(bind0(cx, |this, _, cx| {
                                this.state.ctrl_dropdown_controlled_open =
                                    !this.state.ctrl_dropdown_controlled_open;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                        ),
                ),
        );

    let state_options = vec![DropdownOption::new("idle", "Blend: Multiply").icon("blend-mode")];
    let mut matrix = Row::new().wrap().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().w(px(176.0)).child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        Dropdown::new(
                            SharedString::from(format!("mat-dd-{}", st.label())),
                            state_options.clone(),
                            Some("idle".into()),
                        )
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }
    matrix = matrix.child(
        div().w(px(176.0)).child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Invalid")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Dropdown::new("mat-dd-invalid", state_options, None)
                        .placeholder("Required field…")
                        .invalid(true)
                        .force_state(Some(InteractionState::Idle))
                        .theme(theme.clone())
                        .density(density),
                ),
        ),
    );

    vec![
        component_header_card(StoryId::Dropdown, app, cx),
        section_card_controls(
            "Interactive Dropdowns",
            "Click trigger or press Enter/Space/Arrows · Esc closes · click outside dismisses",
            theme,
            density,
            interactive_section,
        ),
        section_card_controls(
            "Searchable, Compact & Controlled Modes",
            "Live filtering with empty-group pruning, compact 24px bar height, and controlled .open(bool)",
            theme,
            density,
            search_compact_section,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Open (Active) · Disabled · Driven · Invalid",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_combobox(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    let node_items = vec![
        DropdownItem::group("Image Processing"),
        DropdownItem::from(
            DropdownOption::new("invert", "Invert")
                .icon("contrast-2")
                .description("Invert RGB channels"),
        ),
        DropdownItem::from(
            DropdownOption::new("levels", "Levels")
                .icon("adjustments")
                .description("Black, white, and gamma"),
        ),
        DropdownItem::separator(),
        DropdownItem::group("Math"),
        DropdownItem::from(
            DropdownOption::new("math", "Math")
                .icon("cpu")
                .description("Add, subtract, multiply, divide"),
        ),
        DropdownItem::from(
            DropdownOption::new("sum", "Sum")
                .icon("sum")
                .description("Add a list of numbers")
                .disabled(true),
        ),
    ];

    let interactive = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Field mode")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Combobox::from_items(
                        "combo-live",
                        node_items.clone(),
                        app.state.ctrl_combobox.clone(),
                    )
                    .placeholder("Search nodes…")
                    .empty_text("No matching nodes")
                    .width(px(240.0))
                    .disabled(dis)
                    .driven(drv)
                    .on_select(bind(cx, |this, val, _, cx| {
                        this.state.ctrl_combobox = Some(val);
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Expanded panel")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Combobox::from_items("combo-expanded", node_items, None)
                        .placeholder("Search nodes…")
                        .empty_text("No nodes accept this socket")
                        .width(px(280.0))
                        .max_menu_height(px(220.0))
                        .expanded(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let matrix = Row::new()
        .wrap()
        .gap_medium()
        .theme(theme.clone())
        .children(INPUT_STATES.into_iter().map(|state| {
            let label = match state {
                InteractionState::Idle => "Idle",
                InteractionState::Hover => "Hover",
                InteractionState::Active => "Active",
                InteractionState::Disabled => "Disabled",
                InteractionState::Driven => "Driven",
                InteractionState::Danger => "Danger",
            };
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new(label)
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Combobox::new(
                        format!("combo-state-{label}"),
                        vec![
                            DropdownOption::new("invert", "Invert").icon("contrast-2"),
                            DropdownOption::new("levels", "Levels").icon("adjustments"),
                        ],
                        Some("invert".into()),
                    )
                    .width(px(180.0))
                    .invalid(state == InteractionState::Danger)
                    .force_state(Some(state))
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
                )
                .into_any_element()
        }))
        .child(
            Column::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Text::new("Empty")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(
                    Combobox::new("combo-empty", Vec::new(), None)
                        .placeholder("Search nodes…")
                        .empty_text("No nodes accept this socket")
                        .width(px(220.0))
                        .expanded(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    vec![
        component_header_card(StoryId::Combobox, app, cx),
        section_card_controls(
            "Search field and expanded panel",
            "Type to filter · Up/Down/Home/End · Enter selects · Esc closes the field popup",
            theme,
            density,
            interactive,
        ),
        section_card_controls(
            "State matrix",
            "Idle · Hover · Active · Disabled · Driven · empty list",
            theme,
            density,
            matrix,
        ),
    ]
}

pub fn render_color_picker(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;
    let medium_r = px(theme.frame.radius(FrameTier::Medium));

    let demo_color_opacity = ColorFill::LinearGradient(LinearGradient::new(
        135.0,
        vec![
            GradientStop::new(0.0, Color::hex(0xf7995e).with_alpha(1.0)),
            GradientStop::new(0.55, Color::hex(0xf38ba8).with_alpha(0.80)),
            GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.12)),
        ],
    ));
    let demo_color_grad = ColorFill::LinearGradient(LinearGradient::two_stop(
        135.0,
        Color::hex(0xf7995e),
        Color::hex(0xc77dff),
    ));
    let demo_opacity_fade =
        ColorFill::LinearGradient(LinearGradient::opacity_fade(180.0, Color::hex(0xf7995e)));
    let demo_alpha_vignette = ColorFill::LinearGradient(LinearGradient::new(
        90.0,
        vec![
            GradientStop::new(0.0, Color::hex(0x89b4fa).with_alpha(0.0)),
            GradientStop::new(0.5, Color::hex(0x89b4fa).with_alpha(0.85)),
            GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.0)),
        ],
    ));
    let demo_solid = ColorFill::Solid(app.state.ctrl_color);

    let mode_badge_text = match &app.state.ctrl_fill {
        ColorFill::Solid(c) => format!("Solid · {} · α {:.0}%", c.to_hex(), c.a * 100.0),
        ColorFill::LinearGradient(g) => format!("Linear · {}", g.summary_label()),
        ColorFill::RadialGradient(g) => g.summary_label(),
        ColorFill::ConicGradient(g) => g.summary_label(),
        ColorFill::DiamondGradient(g) => g.summary_label(),
        ColorFill::FreeformGradient(g) => g.summary_label(),
    };

    let stage = div()
        .relative()
        .w_full()
        .h(px(156.0))
        .rounded(medium_r)
        .overflow_hidden()
        .child(
            FillPreview::new(Color::TRANSPARENT)
                .radius(medium_r)
                .checkerboard(true)
                .bordered(false)
                .fill_size()
                .theme(theme.clone())
                .density(density),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(theme.frame.gap(FrameTier::Small)))
                .child(
                    Text::new("Canvas Backdrop · Opacity Layer")
                        .md()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            Badge::new("Layer A")
                                .color(theme.accent)
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Badge::new("Alpha Reveal")
                                .color(theme.status.info)
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .child(
            div().absolute().inset_0().child(
                FillPreview::new(app.state.ctrl_fill.clone())
                    .radius(medium_r)
                    .checkerboard(false)
                    .bordered(false)
                    .fill_size()
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .child(
            div()
                .absolute()
                .top(px(theme.frame.large.padding))
                .right(px(theme.frame.large.padding))
                .child(
                    Badge::new(mode_badge_text)
                        .mono()
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(medium_r)
                .border_1()
                .border_color(to_hsla(theme.border)),
        );

    let quick_demos = Row::new()
        .wrap()
        .gap_small()
        .theme(theme.clone())
        .child({
            let f = demo_color_opacity.clone();
            let active = app.state.ctrl_fill == f;
            Button::new("Color + Opacity")
                .id("cp-demo-color-opacity")
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_fill = f.clone();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
        })
        .child({
            let f = demo_color_grad.clone();
            let active = app.state.ctrl_fill == f;
            Button::new("Color Gradient")
                .id("cp-demo-color-grad")
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_fill = f.clone();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
        })
        .child({
            let f = demo_opacity_fade.clone();
            let active = app.state.ctrl_fill == f;
            Button::new("Opacity Fade")
                .id("cp-demo-opacity-fade")
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_fill = f.clone();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
        })
        .child({
            let f = demo_alpha_vignette.clone();
            let active = app.state.ctrl_fill == f;
            Button::new("Alpha Vignette")
                .id("cp-demo-alpha-vignette")
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_fill = f.clone();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
        })
        .child({
            let f = demo_solid.clone();
            let active = app.state.ctrl_fill == f;
            Button::new("Solid")
                .id("cp-demo-solid")
                .compact()
                .selected(active)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_fill = f.clone();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
        });

    let mut stop_badges = Row::new().wrap().gap_small().theme(theme.clone());
    match &app.state.ctrl_fill {
        ColorFill::Solid(c) => {
            stop_badges = stop_badges.child(
                Badge::new(format!("{} · α {:.0}%", c.to_hex(), c.a * 100.0))
                    .mono()
                    .color(*c)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        ColorFill::LinearGradient(g) => {
            for (ix, stop) in g.stops.iter().enumerate() {
                stop_badges = stop_badges.child(
                    Badge::new(format!(
                        "#{} {} · {:.0}% · α {:.0}%",
                        ix + 1,
                        stop.color.to_hex(),
                        stop.position * 100.0,
                        stop.color.a * 100.0
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                );
            }
        }
        ColorFill::RadialGradient(g) => {
            for (ix, stop) in g.stops.iter().enumerate() {
                stop_badges = stop_badges.child(
                    Badge::new(format!(
                        "#{} {} · {:.0}% · α {:.0}%",
                        ix + 1,
                        stop.color.to_hex(),
                        stop.position * 100.0,
                        stop.color.a * 100.0
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                );
            }
        }
        ColorFill::ConicGradient(g) => {
            for (ix, stop) in g.stops.iter().enumerate() {
                stop_badges = stop_badges.child(
                    Badge::new(format!(
                        "#{} {} · {:.0}% · α {:.0}%",
                        ix + 1,
                        stop.color.to_hex(),
                        stop.position * 100.0,
                        stop.color.a * 100.0
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                );
            }
        }
        ColorFill::DiamondGradient(g) => {
            for (ix, stop) in g.stops.iter().enumerate() {
                stop_badges = stop_badges.child(
                    Badge::new(format!(
                        "#{} {} · {:.0}% · α {:.0}%",
                        ix + 1,
                        stop.color.to_hex(),
                        stop.position * 100.0,
                        stop.color.a * 100.0
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                );
            }
        }
        ColorFill::FreeformGradient(g) => {
            for (ix, pt) in g.points.iter().enumerate() {
                stop_badges = stop_badges.child(
                    Badge::new(format!(
                        "#{} {} · ({:.0}%,{:.0}%)",
                        ix + 1,
                        pt.color.to_hex(),
                        pt.pos[0] * 100.0,
                        pt.pos[1] * 100.0
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                );
            }
        }
    }

    let css_card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            div().w_full().child(
                Text::new(app.state.ctrl_fill.to_css())
                    .xs()
                    .mono()
                    .secondary()
                    .theme(theme.clone()),
            ),
        )
        .child(stop_badges);

    let showcase_right = div().flex_1().min_w(px(320.0)).child(
        Frame::medium()
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                Column::new()
                    .fill()
                    .gap_large()
                    .theme(theme.clone())
                    .child(
                        Row::new()
                            .fill()
                            .justify_between()
                            .theme(theme.clone())
                            .child(
                                Text::new("Live Fill & Opacity Showcase")
                                    .sm()
                                    .semibold()
                                    .secondary()
                                    .theme(theme.clone()),
                            )
                            .child(
                                Text::new("Drag stops or alpha to reveal backdrop")
                                    .xs()
                                    .muted()
                                    .theme(theme.clone()),
                            ),
                    )
                    .child(stage)
                    .child(quick_demos)
                    .child(css_card)
                    .child(Divider::horizontal().theme(theme.clone()))
                    .child(
                        Text::new("Popover Trigger + States")
                            .sm()
                            .semibold()
                            .secondary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Row::new()
                            .wrap()
                            .gap_large()
                            .theme(theme.clone())
                            .child(
                                ColorPicker::fill(
                                    "showcase-picker-fill-trigger",
                                    app.state.ctrl_fill.clone(),
                                )
                                .label("Gradient")
                                .show_hex(true)
                                .open(app.state.ctrl_fill_picker_open)
                                .disabled(dis)
                                .driven(drv)
                                .custom_colors(app.state.ctrl_saved_colors.clone())
                                .custom_gradients(app.state.ctrl_saved_gradients.clone())
                                .on_toggle_open(bind0(cx, |this, _, cx| {
                                    this.state.ctrl_fill_picker_open =
                                        !this.state.ctrl_fill_picker_open;
                                    cx.notify();
                                }))
                                .on_fill_change(bind(cx, |this, f: ColorFill, _, cx| {
                                    this.state.ctrl_fill = f;
                                    cx.notify();
                                }))
                                .on_add_color(bind(cx, |this, c: Color, _, cx| {
                                    if this.state.add_saved_color(c) {
                                        cx.notify();
                                    }
                                }))
                                .on_remove_color(bind(cx, |this, c: Color, _, cx| {
                                    if this.state.remove_saved_color(c) {
                                        cx.notify();
                                    }
                                }))
                                .on_add_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                                    if this.state.add_saved_gradient(g) {
                                        cx.notify();
                                    }
                                }))
                                .on_remove_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                                    if this.state.remove_saved_gradient(&g) {
                                        cx.notify();
                                    }
                                }))
                                .theme(theme.clone())
                                .density(density),
                            )
                            .child(
                                ColorPicker::new("showcase-picker-trigger", app.state.ctrl_color)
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
                                    .on_change(bind(cx, |this, c: Color, _, cx| {
                                        this.state.ctrl_color = c;
                                        cx.notify();
                                    }))
                                    .on_add_color(bind(cx, |this, c: Color, _, cx| {
                                        if this.state.add_saved_color(c) {
                                            cx.notify();
                                        }
                                    }))
                                    .on_remove_color(bind(cx, |this, c: Color, _, cx| {
                                        if this.state.remove_saved_color(c) {
                                            cx.notify();
                                        }
                                    }))
                                    .theme(theme.clone())
                                    .density(density),
                            )
                            .child(
                                ColorPicker::fill(
                                    "showcase-picker-dis",
                                    app.state.ctrl_fill.clone(),
                                )
                                .label("Disabled")
                                .show_hex(true)
                                .disabled(true)
                                .theme(theme.clone())
                                .density(density),
                            )
                            .child(
                                ColorPicker::fill(
                                    "showcase-picker-drv",
                                    app.state.ctrl_fill.clone(),
                                )
                                .label("Driven")
                                .show_hex(true)
                                .driven(true)
                                .theme(theme.clone())
                                .density(density),
                            ),
                    )
                    .child(
                        Text::new(
                            "Supports Solid and multi-stop LinearGradient fills, per-stop HSV / HSL / RGB channels plus Alpha, draggable ramp stops, angle control, CSS copy, and presets.",
                        )
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                    ),
            ),
    );

    let color_picker_showcase = Row::new()
        .wrap()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            ColorPicker::fill("showcase-picker-inline", app.state.ctrl_fill.clone())
                .allow_radial_gradient(true)
                .allow_extended_gradients(true)
                .inline_panel(true)
                .disabled(dis)
                .driven(drv)
                .custom_colors(app.state.ctrl_saved_colors.clone())
                .custom_gradients(app.state.ctrl_saved_gradients.clone())
                .on_fill_change(bind(cx, |this, f: ColorFill, _, cx| {
                    this.state.ctrl_fill = f;
                    cx.notify();
                }))
                .on_add_color(bind(cx, |this, c: Color, _, cx| {
                    if this.state.add_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_remove_color(bind(cx, |this, c: Color, _, cx| {
                    if this.state.remove_saved_color(c) {
                        cx.notify();
                    }
                }))
                .on_add_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                    if this.state.add_saved_gradient(g) {
                        cx.notify();
                    }
                }))
                .on_remove_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                    if this.state.remove_saved_gradient(&g) {
                        cx.notify();
                    }
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(showcase_right);

    let default_triggers = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .children(
            [
                (
                    "showcase-cp-swatch-solid",
                    false,
                    false,
                    false,
                    None,
                    Some("Fill"),
                ),
                (
                    "showcase-cp-swatch-outline",
                    false,
                    false,
                    true,
                    None,
                    Some("Stroke"),
                ),
                ("showcase-cp-swatch-fill", true, false, false, None, None),
                (
                    "showcase-cp-swatch-compact",
                    false,
                    true,
                    false,
                    None,
                    Some("Fill"),
                ),
                (
                    "showcase-cp-swatch-outline-compact",
                    false,
                    true,
                    true,
                    None,
                    Some("Stroke"),
                ),
                (
                    "showcase-cp-swatch-label",
                    false,
                    false,
                    false,
                    Some("Fill"),
                    None,
                ),
                (
                    "showcase-cp-swatch-grad-label",
                    true,
                    false,
                    false,
                    Some("Gradient"),
                    None,
                ),
            ]
            .into_iter()
            .map(|(key, is_fill, compact, outline, label, tooltip)| {
                build_trigger_demo(
                    key, is_fill, false, compact, outline, label, tooltip, app, cx,
                )
            }),
        )
        .child(
            ColorPicker::new("showcase-cp-swatch-dis", app.state.ctrl_color)
                .disabled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ColorPicker::new("showcase-cp-swatch-drv", app.state.ctrl_color)
                .driven(true)
                .theme(theme.clone())
                .density(density),
        );

    let hex_triggers = Row::new().wrap().gap_large().theme(theme.clone()).children(
        [
            ("showcase-cp-hex-solid", false, false, false, None, None),
            (
                "showcase-cp-hex-label",
                false,
                false,
                false,
                Some("Fill"),
                None,
            ),
            ("showcase-cp-hex-fill", true, false, false, None, None),
            ("showcase-cp-hex-compact", false, true, false, None, None),
        ]
        .into_iter()
        .map(|(key, is_fill, compact, outline, label, tooltip)| {
            build_trigger_demo(
                key, is_fill, true, compact, outline, label, tooltip, app, cx,
            )
        }),
    );

    let trigger_variants = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Text::new("Default (show_hex(false) — Swatch Only & Label Only)")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(default_triggers)
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Text::new("Opt-In Readout (.show_hex(true))")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(hex_triggers);

    let mut matrix = Row::new().fill().gap_large().theme(theme.clone());
    for st in INPUT_STATES {
        matrix = matrix.child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(st.label())
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        ColorPicker::new(
                            SharedString::from(format!("mat-cp-{}", st.label())),
                            app.state.ctrl_color,
                        )
                        .show_hex(true)
                        .force_state(Some(st))
                        .theme(theme.clone())
                        .density(density),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::ColorPicker, app, cx),
        section_card(
            "Inline Panel & Live Gradient Showcase",
            "Solid + multi-stop LinearGradient (color & opacity) with live backdrop preview",
            theme,
            density,
            color_picker_showcase,
        ),
        section_card(
            "Trigger Variants (Default Swatch-Only vs HEX Readout)",
            "HEX / gradient readout is hidden by default — opt in with .show_hex(true)",
            theme,
            density,
            trigger_variants,
        ),
        section_card(
            "State Matrix",
            "Idle · Hover · Active · Disabled · Driven",
            theme,
            density,
            matrix,
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn build_trigger_demo(
    key: &'static str,
    is_fill: bool,
    show_hex: bool,
    compact: bool,
    outline: bool,
    label: Option<&'static str>,
    tooltip: Option<&'static str>,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
) -> ColorPicker {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;
    let open = app.state.ctrl_trigger_open.as_deref() == Some(key);
    let toggle_key: SharedString = key.into();
    let close_key: SharedString = key.into();

    let mut picker = if is_fill {
        ColorPicker::fill(key, app.state.ctrl_fill.clone())
            .custom_gradients(app.state.ctrl_saved_gradients.clone())
            .on_fill_change(bind(cx, |this, f: ColorFill, _, cx| {
                this.state.ctrl_fill = f;
                cx.notify();
            }))
            .on_add_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                if this.state.add_saved_gradient(g) {
                    cx.notify();
                }
            }))
            .on_remove_gradient(bind(cx, |this, g: LinearGradient, _, cx| {
                if this.state.remove_saved_gradient(&g) {
                    cx.notify();
                }
            }))
    } else {
        ColorPicker::new(key, app.state.ctrl_color).on_change(bind(cx, |this, c: Color, _, cx| {
            this.state.ctrl_color = c;
            cx.notify();
        }))
    };

    if show_hex {
        picker = picker.show_hex(true);
    }
    if compact {
        picker = picker.compact();
    }
    if outline {
        picker = picker.outline(true);
    }
    if let Some(lbl) = label {
        picker = picker.label(lbl);
    }
    if let Some(tip) = tooltip {
        picker = picker.tooltip(tip);
    }

    picker
        .open(open)
        .disabled(dis)
        .driven(drv)
        .custom_colors(app.state.ctrl_saved_colors.clone())
        .on_toggle_open(bind0(cx, move |this, _, cx| {
            if this.state.ctrl_trigger_open.as_deref() == Some(toggle_key.as_ref()) {
                this.state.ctrl_trigger_open = None;
            } else {
                this.state.ctrl_trigger_open = Some(toggle_key.clone());
            }
            cx.notify();
        }))
        .on_close(bind0(cx, move |this, _, cx| {
            if this.state.ctrl_trigger_open.as_deref() == Some(close_key.as_ref()) {
                this.state.ctrl_trigger_open = None;
                cx.notify();
            }
        }))
        .on_add_color(bind(cx, |this, c: Color, _, cx| {
            if this.state.add_saved_color(c) {
                cx.notify();
            }
        }))
        .on_remove_color(bind(cx, |this, c: Color, _, cx| {
            if this.state.remove_saved_color(c) {
                cx.notify();
            }
        }))
        .theme(theme.clone())
        .density(density)
}

pub fn render_popover(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;
    let sizes = density.sizes();

    let playground_placements = [
        PopoverPlacement::TopLeft,
        PopoverPlacement::TopCenter,
        PopoverPlacement::TopRight,
        PopoverPlacement::BottomLeft,
        PopoverPlacement::BottomCenter,
        PopoverPlacement::BottomRight,
        PopoverPlacement::LeftCenter,
        PopoverPlacement::RightCenter,
    ];

    let mut placement_pills = Row::new().wrap().gap_small().theme(theme.clone());
    for pl in playground_placements {
        let selected = app.state.ctrl_popover_placement == pl;
        placement_pills = placement_pills.child(
            Button::new(pl.label())
                .id(SharedString::from(format!("pop-place-{}", pl.label())))
                .compact()
                .selected(selected)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.ctrl_popover_placement = pl;
                    this.state.ctrl_popover_open = true;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    let tier_ix = match app.state.ctrl_popover_tier {
        FrameTier::Small => 0,
        FrameTier::Medium => 1,
        FrameTier::Large => 2,
    };
    let tier_picker = SegmentedControl::new(
        "pop-tier-seg",
        vec![
            SegmentedOption::new("Small Frame"),
            SegmentedOption::new("Medium Frame"),
            SegmentedOption::new("Large Frame"),
        ],
        tier_ix,
    )
    .on_select(bind(cx, |this, ix, _, cx| {
        this.state.ctrl_popover_tier = match ix {
            0 => FrameTier::Small,
            2 => FrameTier::Large,
            _ => FrameTier::Medium,
        };
        this.state.ctrl_popover_open = true;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let trigger_btn = Button::new(if app.state.ctrl_popover_open {
        "Close Popover"
    } else {
        "Open Popover"
    })
    .id("pop-playground-trigger")
    .icon("anchor")
    .selected(app.state.ctrl_popover_open)
    .disabled(dis)
    .on_click(bind0(cx, |this, _, cx| {
        this.state.ctrl_popover_open = !this.state.ctrl_popover_open;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let tier_label = match app.state.ctrl_popover_tier {
        FrameTier::Small => "Small Frame",
        FrameTier::Medium => "Medium Frame",
        FrameTier::Large => "Large Frame",
    };

    let playground_body: AnyElement = match app.state.ctrl_popover_tier {
        FrameTier::Large => Frame::medium()
            .transparent()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(format!(
                    "{} · {}",
                    app.state.ctrl_popover_placement.label(),
                    tier_label
                ))
                .md()
                .semibold()
                .primary()
                .nowrap()
                .theme(theme.clone()),
            )
            .child(
                Text::new("Large Popover wraps content in Frame::medium() -> Small controls.")
                    .xs()
                    .secondary()
                    .theme(theme.clone()),
            )
            .into_any_element(),
        FrameTier::Medium => Frame::small()
            .transparent()
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(app.state.ctrl_popover_placement.label())
                    .xs()
                    .secondary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Badge::new(tier_label)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            )
            .into_any_element(),
        FrameTier::Small => div()
            .px(px(sizes.inset_x_compact))
            .h(px(sizes.chip))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .child(
                Text::new(app.state.ctrl_popover_placement.label())
                    .xs()
                    .primary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Text::new("Small")
                    .xs()
                    .mono()
                    .muted()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .into_any_element(),
    };

    let playground_popover = Popover::new("story-pop-playground")
        .trigger(trigger_btn)
        .open(app.state.ctrl_popover_open && !dis)
        .placement(app.state.ctrl_popover_placement)
        .frame_tier(app.state.ctrl_popover_tier)
        .on_close(bind0(cx, |this, _, cx| {
            this.state.ctrl_popover_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density)
        .child(playground_body);

    let playground_stage = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_large()
                .theme(theme.clone())
                .child(placement_pills)
                .child(tier_picker),
        )
        .child(
            div()
                .w_full()
                .h(px(220.0))
                .rounded(px(theme.frame.radius(FrameTier::Medium)))
                .bg(to_hsla(theme.canvas.bg))
                .border_1()
                .border_color(to_hsla(theme.border))
                .flex()
                .items_center()
                .justify_center()
                .child(playground_popover),
        );

    // 2. Path Edit Mode ObjectBar Showcase (the exact pattern refactored from toolbar.rs)
    let radius_val = app.state.ctrl_popover_radius;
    let on_radius_change = bind(cx, |this, value: f32, _, cx| {
        this.state.ctrl_popover_radius = value.max(0.0);
        cx.notify();
    });
    let on_round_toggle = bind0(cx, |this, _, cx| {
        this.state.ctrl_popover_toolbar_open = !this.state.ctrl_popover_toolbar_open;
        cx.notify();
    });
    let on_round_close = bind0(cx, |this, _, cx| {
        this.state.ctrl_popover_toolbar_open = false;
        cx.notify();
    });
    let path_bar_preview = ObjectBar::empty()
        .id("story-pop-path-bar")
        .section([
            ObjectBarItem::icon_button("story-pop-mode", "vector-bezier")
                .selected(true)
                .tooltip("Edit Mode"),
        ])
        .section_with(move |g| {
            g.item(
                ObjectBarItem::icon_button("story-pop-corner", "stroke-dynamic")
                    .tooltip("Corner point"),
            )
            .item(
                ObjectBarItem::icon_button("story-pop-curve", "stroke-curved")
                    .tooltip("Curved point"),
            )
            .item(
                ObjectBarItem::popover("story-pop-round-btn", "border-corner-rounded")
                    .selected(app.state.ctrl_popover_toolbar_open)
                    .disabled(dis)
                    .tooltip("Round corner")
                    .open(app.state.ctrl_popover_toolbar_open && !dis)
                    .placement(PopoverPlacement::BottomLeft)
                    .frame(Frame::medium().row().align_center())
                    .on_click(on_round_toggle)
                    .on_close(on_round_close)
                    .content(move |theme, density| {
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
                                NumberInput::new("story-pop-radius", radius_val, 0.0..=512.0)
                                    .integer()
                                    .compact()
                                    .show_steppers(false)
                                    .show_label(false)
                                    .width(NumberInput::compact_digits_width(3, theme, density))
                                    .on_change(on_radius_change)
                                    .theme(theme.clone())
                                    .density(density),
                            )
                            .into_any_element()
                    }),
            )
        })
        .section([ObjectBarItem::badge(format!("Radius {:.0}", radius_val)).mono()])
        .theme(theme.clone())
        .density(density);

    let toolbar_stage = div()
        .w_full()
        .pt(px(12.0))
        .pb(px(56.0))
        .flex()
        .justify_center()
        .child(path_bar_preview);

    // 3. Custom Frame & Content Presets
    let custom_large_open = app.state.ctrl_popover_custom_open.as_deref() == Some("large") && !dis;
    let custom_small_open = app.state.ctrl_popover_custom_open.as_deref() == Some("small") && !dis;
    let custom_top_open = app.state.ctrl_popover_custom_open.as_deref() == Some("top") && !dis;

    let custom_row = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Popover::new("story-pop-custom-large")
                .trigger(
                    Button::new("Custom Floating Card (TopCenter)")
                        .id("story-pop-custom-large-btn")
                        .compact()
                        .selected(custom_large_open)
                        .disabled(dis)
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.ctrl_popover_custom_open = if this
                                .state
                                .ctrl_popover_custom_open
                                .as_deref()
                                == Some("large")
                            {
                                None
                            } else {
                                Some("large".into())
                            };
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .open(custom_large_open)
                .placement(PopoverPlacement::TopCenter)
                .frame(Frame::floating().width(px(240.0)))
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.ctrl_popover_custom_open = None;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
                .child(
                    Frame::medium()
                        .surface(SurfaceKind::Field)
                        .bordered(true)
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Custom Frame::floating()")
                                .sm()
                                .semibold()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Text::new("Caller-supplied card layout anchored at TopCenter.")
                                .xs()
                                .secondary()
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    Frame::medium()
                        .transparent()
                        .row()
                        .justify_between()
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Badge::new("Large · 18px")
                                .mono()
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Button::new("Done")
                                .id("story-pop-custom-done")
                                .compact()
                                .primary()
                                .on_click(bind0(cx, |this, _, cx| {
                                    this.state.ctrl_popover_custom_open = None;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .child(
            Popover::new("story-pop-custom-small")
                .trigger(
                    Button::new("Small Frame (BottomCenter)")
                        .id("story-pop-custom-small-btn")
                        .compact()
                        .selected(custom_small_open)
                        .disabled(dis)
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.ctrl_popover_custom_open = if this
                                .state
                                .ctrl_popover_custom_open
                                .as_deref()
                                == Some("small")
                            {
                                None
                            } else {
                                Some("small".into())
                            };
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .open(custom_small_open)
                .placement(PopoverPlacement::BottomCenter)
                .frame(Frame::small().row().align_center())
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.ctrl_popover_custom_open = None;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density)
                .child(
                    div()
                        .px(px(sizes.inset_x_compact))
                        .h(px(sizes.chip))
                        .flex()
                        .items_center()
                        .child(
                            Text::new("Compact Small Popover")
                                .xs()
                                .primary()
                                .nowrap()
                                .theme(theme.clone()),
                        ),
                ),
        )
        .child(
            Popover::new("story-pop-custom-top")
                .trigger(
                    Button::new("TopLeft Anchor")
                        .id("story-pop-custom-top-btn")
                        .compact()
                        .selected(custom_top_open)
                        .disabled(dis)
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.ctrl_popover_custom_open =
                                if this.state.ctrl_popover_custom_open.as_deref() == Some("top") {
                                    None
                                } else {
                                    Some("top".into())
                                };
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .open(custom_top_open)
                .placement(PopoverPlacement::TopLeft)
                .frame(Frame::medium().row().align_center())
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.ctrl_popover_custom_open = None;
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
                            Text::new("TopLeft")
                                .xs()
                                .primary()
                                .nowrap()
                                .theme(theme.clone()),
                        )
                        .child(
                            Badge::new("auto-flip")
                                .mono()
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        );

    vec![
        component_header_card(StoryId::Popover, app, cx),
        section_card(
            "Placement & Frame Tier Playground",
            "TopLeft, TopCenter, TopRight, BottomLeft, BottomCenter, BottomRight, LeftCenter, RightCenter × Small/Medium/Large",
            theme,
            density,
            playground_stage,
        ),
        section_card(
            "Path Edit Mode ObjectBar Showcase",
            "Round Corner button in ObjectBar opening a BottomLeft Medium-Frame Radius popover",
            theme,
            density,
            toolbar_stage,
        ),
        section_card_controls(
            "Custom Frame & Content Presets",
            "Caller-supplied Frame::floating(), Frame::small(), and custom placement triggers",
            theme,
            density,
            custom_row,
        ),
    ]
}

pub fn render_submenu(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let dis = app.state.story_disabled;

    let shape_items = vec![
        SubmenuItem::action("rect", "Rectangle")
            .icon("square")
            .shortcut("R"),
        SubmenuItem::action("ellipse", "Ellipse")
            .icon("circle")
            .shortcut("E"),
        SubmenuItem::action("polygon", "Polygon")
            .icon("hexagon")
            .shortcut("H"),
    ];

    let active_shape_icon = match app.state.submenu_selected_shape.as_ref() {
        "rect" => "square",
        "ellipse" => "circle",
        "polygon" => "hexagon",
        _ => "circle-square",
    };

    let shapes_trigger = Button::toolbar_icon("circle-square")
        .id("story-sub-shapes-btn")
        .frame_tier(FrameTier::Medium)
        .selected(app.state.submenu_shapes_open)
        .disabled(dis)
        .on_click(bind0(cx, |this, _, cx| {
            this.state.submenu_shapes_open = !this.state.submenu_shapes_open;
            this.state.submenu_bookmarks_open = false;
            this.state.submenu_empty_open = false;
            this.state.submenu_variants_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let shapes_submenu = Submenu::new("story-sub-shapes", shape_items)
        .trigger(shapes_trigger)
        .open(app.state.submenu_shapes_open && !dis)
        .active_id(Some(app.state.submenu_selected_shape.clone()))
        .placement(PopoverPlacement::RightTop)
        .on_select(bind(cx, |this, id: SharedString, _, cx| {
            this.state.submenu_selected_shape = id.clone();
            this.state.submenu_last_action = SharedString::from(format!("Shape: {id}"));
            cx.notify();
        }))
        .on_close(bind0(cx, |this, _, cx| {
            this.state.submenu_shapes_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let bookmark_items: Vec<SubmenuItem> = (1..=10)
        .map(|ix| {
            SubmenuItem::action(
                SharedString::from(format!("bookmark-{ix}")),
                SharedString::from(format!("Bookmark Section {ix}")),
            )
            .icon("bookmark")
        })
        .collect();

    let bookmarks_trigger = Button::toolbar_icon("bookmark")
        .id("story-sub-bookmarks-btn")
        .frame_tier(FrameTier::Medium)
        .selected(app.state.submenu_bookmarks_open)
        .disabled(dis)
        .on_click(bind0(cx, |this, _, cx| {
            this.state.submenu_bookmarks_open = !this.state.submenu_bookmarks_open;
            this.state.submenu_shapes_open = false;
            this.state.submenu_empty_open = false;
            this.state.submenu_variants_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let bookmarks_submenu = Submenu::new("story-sub-bookmarks", bookmark_items)
        .trigger(bookmarks_trigger)
        .open(app.state.submenu_bookmarks_open && !dis)
        .placement(PopoverPlacement::RightTop)
        .width(px(260.0))
        .max_height(px(220.0))
        .close_on_select(false)
        .on_select(bind(cx, |this, id, _, cx| {
            this.state.submenu_last_action = SharedString::from(format!("Jump: {id}"));
            cx.notify();
        }))
        .on_close(bind0(cx, |this, _, cx| {
            this.state.submenu_bookmarks_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let empty_trigger = Button::new("Empty State")
        .id("story-sub-empty-btn")
        .compact()
        .icon("bookmark-off")
        .selected(app.state.submenu_empty_open)
        .disabled(dis)
        .on_click(bind0(cx, |this, _, cx| {
            this.state.submenu_empty_open = !this.state.submenu_empty_open;
            this.state.submenu_shapes_open = false;
            this.state.submenu_bookmarks_open = false;
            this.state.submenu_variants_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let empty_submenu = Submenu::new("story-sub-empty", Vec::new())
        .trigger(empty_trigger)
        .open(app.state.submenu_empty_open && !dis)
        .placement(PopoverPlacement::BottomLeft)
        .empty_text("No bookmarks")
        .on_close(bind0(cx, |this, _, cx| {
            this.state.submenu_empty_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let variant_items = vec![
        SubmenuItem::section("Utility Tools"),
        SubmenuItem::action("frame", "Container")
            .icon("package")
            .description("Container artboard"),
        SubmenuItem::action("todo", "Todo List")
            .icon("list-check")
            .description("Checklist card"),
        SubmenuItem::separator(),
        SubmenuItem::action("table", "Table (Disabled)")
            .icon("table")
            .disabled(true),
        SubmenuItem::action("reset", "Clear Tools")
            .icon("trash")
            .shortcut("Del")
            .danger(true),
    ];

    let variants_trigger = Button::new("Sections & States (Large)")
        .id("story-sub-variants-btn")
        .compact()
        .icon("tools")
        .selected(app.state.submenu_variants_open)
        .disabled(dis)
        .on_click(bind0(cx, |this, _, cx| {
            this.state.submenu_variants_open = !this.state.submenu_variants_open;
            this.state.submenu_shapes_open = false;
            this.state.submenu_bookmarks_open = false;
            this.state.submenu_empty_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let variants_submenu = Submenu::new("story-sub-variants", variant_items)
        .trigger(variants_trigger)
        .open(app.state.submenu_variants_open && !dis)
        .placement(PopoverPlacement::BottomLeft)
        .frame_tier(FrameTier::Large)
        .compact()
        .width(px(250.0))
        .on_select(bind(cx, |this, id, _, cx| {
            this.state.submenu_last_action = SharedString::from(format!("Action: {id}"));
            cx.notify();
        }))
        .on_close(bind0(cx, |this, _, cx| {
            this.state.submenu_variants_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let playground = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(shapes_submenu)
        .child(bookmarks_submenu)
        .child(empty_submenu)
        .child(variants_submenu)
        .child(
            Badge::new(format!("Selected: {}", app.state.submenu_selected_shape))
                .icon(active_shape_icon)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(app.state.submenu_last_action.clone())
                .mono()
                .theme(theme.clone())
                .density(density),
        );

    vec![
        component_header_card(StoryId::Submenu, app, cx),
        section_card_controls(
            "Flyout Submenus (Shapes, Scrollable List, Empty State, Sections)",
            "Click any trigger to open its anchored Submenu; click outside or press Escape to dismiss",
            theme,
            density,
            playground,
        ),
    ]
}

pub fn render_tooltip(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let static_cards = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Tooltip::new("Rectangle Tool")
                .description("R")
                .placement(TooltipPlacement::Right)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Tooltip::new("Connect Output Socket")
                .description("K")
                .placement(TooltipPlacement::Bottom)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Tooltip::new("Duplicate Selection")
                .description("Ctrl+D")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Tooltip::new("Simple Tooltip (no shortcut)")
                .theme(theme.clone())
                .density(density),
        );

    let frame_tiers = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Tooltip::new("Medium Frame (Default)")
                .description("M")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Tooltip::new("Large Frame")
                .description("L")
                .frame_tier(FrameTier::Large)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Tooltip::new("Small Frame")
                .description("S")
                .frame_tier(FrameTier::Small)
                .theme(theme.clone())
                .density(density),
        );

    let hover_targets = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Button::toolbar_icon("pointer")
                .id("tip-hover-select")
                .tooltip("Select Tool")
                .tooltip_shortcut("V")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::toolbar_icon("plug-connected")
                .id("tip-hover-node")
                .tooltip("Connect Output Socket")
                .tooltip_shortcut("K")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Hover Button for Live Tooltip")
                .id("tip-hover-btn")
                .icon("message")
                .tooltip("Floating Tooltip")
                .tooltip_shortcut("Ctrl+T")
                .theme(theme.clone())
                .density(density),
        );

    vec![
        component_header_card(StoryId::Tooltip, app, cx),
        section_card(
            "Static Tooltip Previews",
            "Medium Frame floating surface (default) with title + mono shortcut chip",
            theme,
            density,
            static_cards,
        ),
        section_card(
            "Frame Tiers",
            "Default Medium Frame vs explicit Large and Small .frame_tier(...) overrides",
            theme,
            density,
            frame_tiers,
        ),
        section_card_controls(
            "Interactive Hover Triggers",
            "Hover any button below to trigger TooltipView",
            theme,
            density,
            hover_targets,
        ),
    ]
}

pub fn render_badge(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let outlined = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Badge::new("Default Outlined")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("With Icon")
                .icon("tag")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("R 12px")
                .icon("square")
                .theme(theme.clone())
                .density(density),
        );

    let filled = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Badge::new("Accent")
                .icon("sparkles")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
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
            Badge::new("Error")
                .icon("alert-circle")
                .color(theme.status.error)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("Info")
                .icon("info-circle")
                .color(theme.status.info)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new("Driven Property")
                .icon("link")
                .color(theme.node.driven_fg)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    vec![
        component_header_card(StoryId::Badge, app, cx),
        section_card_controls(
            "Outlined Badges",
            "Neutral field background with subtle hairline border",
            theme,
            density,
            outlined,
        ),
        section_card_controls(
            "Filled Status Badges",
            "Accent · Success · Warning · Error · Info · Driven",
            theme,
            density,
            filled,
        ),
    ]
}

pub fn render_snackbar(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let mut snackbar_col = Column::new().fill().gap_large().theme(theme.clone());

    for kind in SnackbarKind::ALL {
        let mut sb = Snackbar::new(kind, format!("{} — Saved workspace snapshot", kind.label()))
            .theme(theme.clone())
            .density(density);

        if kind == SnackbarKind::Info {
            if app.state.ctrl_snackbar_visible {
                sb = sb.action("Undo", bind0(cx, |_, _, _| {})).on_dismiss(bind0(
                    cx,
                    |this, _, cx| {
                        this.state.ctrl_snackbar_visible = false;
                        cx.notify();
                    },
                ));
            } else {
                snackbar_col = snackbar_col.child(
                    Frame::medium()
                        .transparent()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Button::new("Restore Info Snackbar")
                                .id("restore-sb")
                                .compact()
                                .icon("bell")
                                .on_click(bind0(cx, |this, _, cx| {
                                    this.state.ctrl_snackbar_visible = true;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                );
                continue;
            }
        }
        snackbar_col = snackbar_col.child(sb);
    }

    vec![
        component_header_card(StoryId::Snackbar, app, cx),
        section_card(
            "Snackbar Kinds",
            "Success · Warning · Error · Info (click × on Info to test dismiss/restore)",
            theme,
            density,
            snackbar_col,
        ),
    ]
}

pub fn render_progress_bar(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let interactive = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            div().w(px(340.0)).child(
                Slider::new("prog-driver", app.state.ctrl_progress, 0.0..=1.0)
                    .label("Adjust Progress")
                    .precision(2)
                    .on_change(bind(cx, |this, v, _, cx| {
                        this.state.ctrl_progress = v;
                        this.state.ctrl_slider = v;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .child(
            ProgressBar::new(app.state.ctrl_progress)
                .id("story-pb-linked")
                .label("Accent Progress (linked)")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ProgressBar::new(0.88)
                .label("OCR / Asset Decode (Success)")
                .color(theme.status.success)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ProgressBar::new(0.45)
                .label("Exporting .duckx archive (Warning)")
                .color(theme.status.warning)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ProgressBar::new(0.60)
                .show_percent(false)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ProgressBar::indeterminate(0.42)
                .label("Saving document… (Indeterminate)")
                .width(px(260.0))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            ProgressBar::indeterminate_auto("story-pb-auto")
                .label("Auto-animated Indeterminate (synced 60 FPS)")
                .width(px(260.0))
                .theme(theme.clone())
                .density(density),
        );

    vec![
        component_header_card(StoryId::ProgressBar, app, cx),
        section_card_controls(
            "ProgressBar Variants",
            "Uses frame.radius_min (2px) with optional label, percent & status color",
            theme,
            density,
            interactive,
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
pub fn build_demo_floating_modal(
    id: &'static str,
    geometry: ModalGeometry,
    draggable: bool,
    resizable: bool,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    on_geometry: impl Fn(&mut StoryApp, ModalGeometry, &mut Window, &mut Context<StoryApp>) + 'static,
    on_close: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
) -> Modal {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    Modal::new("Export Canvas Package")
        .id(id)
        .icon("package")
        .subtitle("Drag title bar to move · drag edges or corners to resize")
        .floating(geometry)
        .draggable(draggable)
        .resizable(resizable)
        .on_geometry_change(bind(cx, on_geometry))
        .on_close(bind0(cx, on_close))
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .flex_1()
                .min_h_0()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(
                        "Floating Modal uses ModalGeometry with absolute delta drag math, 8-way resize, min_size & viewport clamping.",
                    )
                    .base()
                    .secondary()
                    .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("Action clicked {}×", app.state.modal_demo_count))
                        .icon("check")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .action(
            Button::new("Reset")
                .id(SharedString::from(format!("{id}-reset")))
                .ghost()
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.modal_demo_count = 0;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .action(
            Button::new("Confirm")
                .id(SharedString::from(format!("{id}-confirm")))
                .primary()
                .icon("check")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.modal_demo_count += 1;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .theme(theme.clone())
        .density(density)
}

pub fn render_modal(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let medium_r = px(theme.frame.radius(FrameTier::Medium));
    let geom = app.state.modal_demo_geometry;
    let popped_out = app.state.floating_overlay_kind == Some(FloatingOverlayKind::Generic);

    let controls_bar = Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_large()
        .theme(theme.clone())
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Switch::new("modal-demo-draggable", app.state.modal_demo_draggable)
                        .label("Draggable")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.modal_demo_draggable = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Switch::new("modal-demo-resizable", app.state.modal_demo_resizable)
                        .label("Resizable")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.modal_demo_resizable = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Badge::new(format!(
                        "pos {:.0},{:.0} · {:.0}×{:.0}",
                        geom.position.x.as_f32(),
                        geom.position.y.as_f32(),
                        geom.size.width.as_f32(),
                        geom.size.height.as_f32(),
                    ))
                    .mono()
                    .theme(theme.clone())
                    .density(density),
                )
                .child(
                    Button::new("Reset")
                        .id("modal-demo-reset-geom")
                        .compact()
                        .icon("refresh")
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.modal_demo_geometry =
                                StoryState::default_modal_demo_geometry();
                            this.state.modal_demo_open = true;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new(if popped_out {
                        "Dock to Stage"
                    } else {
                        "Pop Out to Window"
                    })
                    .id("modal-demo-popout")
                    .compact()
                    .primary()
                    .icon("external-link")
                    .on_click(bind0(cx, |this, window, cx| {
                        if this.state.floating_overlay_kind == Some(FloatingOverlayKind::Generic) {
                            this.state.floating_overlay_kind = None;
                        } else {
                            this.state.floating_overlay_kind = Some(FloatingOverlayKind::Generic);
                            this.state.floating_overlay_geometry = ModalGeometry::centered(
                                window.viewport_size(),
                                size(px(460.0), px(290.0)),
                                size(px(300.0), px(220.0)),
                            );
                        }
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        );

    let bg_target = Button::new(format!(
        "Canvas Target — Clicked {}×",
        app.state.modal_demo_canvas_clicks
    ))
    .id("modal-canvas-bg-btn")
    .icon("pointer")
    .on_click(bind0(cx, |this, _, cx| {
        this.state.modal_demo_canvas_clicks += 1;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let mut stage = div()
        .relative()
        .w_full()
        .h(px(460.0))
        .rounded(medium_r)
        .bg(to_hsla(theme.canvas.bg))
        .border_1()
        .border_color(to_hsla(theme.border))
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .p(px(theme.frame.large.padding))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    Row::new()
                        .fill()
                        .justify_between()
                        .theme(theme.clone())
                        .child(
                            Text::new("Interactive Canvas Backdrop (non-blocking outside modal)")
                                .xs()
                                .muted()
                                .theme(theme.clone()),
                        )
                        .child(bg_target),
                )
                .when(popped_out, |d| {
                    d.child(
                        div().flex_1().flex().items_center().justify_center().child(
                            Button::new("Popped Out — Return to Stage")
                                .id("modal-demo-return-stage")
                                .primary()
                                .icon("app-window")
                                .on_click(bind0(cx, |this, _, cx| {
                                    this.state.floating_overlay_kind = None;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                    )
                })
                .when(!popped_out && !app.state.modal_demo_open, |d| {
                    d.child(
                        div().flex_1().flex().items_center().justify_center().child(
                            Button::new("Reopen Modal")
                                .id("modal-demo-reopen")
                                .primary()
                                .icon("app-window")
                                .on_click(bind0(cx, |this, _, cx| {
                                    this.state.modal_demo_open = true;
                                    cx.notify();
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                    )
                })
                .when(popped_out || app.state.modal_demo_open, |d| d.child(div())),
        );

    if !popped_out && app.state.modal_demo_open {
        stage = stage.child(build_demo_floating_modal(
            "story-floating-modal",
            geom,
            app.state.modal_demo_draggable,
            app.state.modal_demo_resizable,
            app,
            cx,
            |this, next, _, cx| {
                this.state.modal_demo_geometry = next;
                cx.notify();
            },
            |this, _, cx| {
                this.state.modal_demo_open = false;
                cx.notify();
            },
        ));
    }

    vec![
        component_header_card(StoryId::Modal, app, cx),
        section_card_controls(
            "Floating Modal Controls",
            "Toggle Draggable / Resizable, inspect live geometry, or pop out over the full window",
            theme,
            density,
            controls_bar,
        ),
        section_card(
            "Floating Modal Stage",
            "Drag header to move · drag any edge/corner to resize · click Canvas Target to verify pass-through",
            theme,
            density,
            stage,
        ),
    ]
}
