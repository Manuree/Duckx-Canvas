//! Right-hand Live Theme Inspector island (ARCHITECTURE.md §4.1, ROADMAP Phase 1.1).

use gpui::prelude::*;
use gpui::{Context, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_duckx::{
    Badge, Button, Color, ColorPicker, Column, Density, Divider, Elevation, Frame, FrameTier, Icon,
    MotionPreference, Row, Slider, SurfaceKind, SwatchGrid, Switch, Text, ThemeEditorEvent,
    TokenValue, apply_motion_preference, to_hsla,
};

use crate::state::StoryId;
use crate::stories::{bind, bind0};
use crate::story_shell::StoryApp;

pub fn render_theme_inspector(app: &StoryApp, cx: &mut Context<StoryApp>) -> impl IntoElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let rules = theme.frame.rules();
    let violations = theme.frame.validate();
    let is_read_only = app.state.active_is_read_only();

    // Compact theme selector (Built-in + User) with lock & mini swatches
    let mut theme_list = Column::new()
        .fill()
        .gap_small()
        .theme(theme.clone())
        .density(density);

    for entry in app.state.catalog.entries() {
        let active = entry.id == app.state.active_theme_id;
        let id: SharedString = entry.id.clone().into();
        let sw = if active {
            theme.swatches()
        } else {
            entry.swatches()
        };
        let sw_row = Row::new()
            .gap_small()
            .theme(theme.clone())
            .child(
                div()
                    .w(px(sizes.icon_xs))
                    .h(px(sizes.icon_xs))
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(sw.canvas_bg))
                    .border_1()
                    .border_color(to_hsla(theme.border)),
            )
            .child(
                div()
                    .w(px(sizes.icon_xs))
                    .h(px(sizes.icon_xs))
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(sw.panel_bg))
                    .border_1()
                    .border_color(to_hsla(theme.border)),
            )
            .child(
                div()
                    .w(px(sizes.icon_xs))
                    .h(px(sizes.icon_xs))
                    .rounded_full()
                    .bg(to_hsla(sw.accent)),
            );

        let mut btn = Button::new(entry.name.clone())
            .id(SharedString::from(format!("insp-theme-{}", entry.id)))
            .compact()
            .fill()
            .selected(active)
            .on_click(bind0(cx, move |this, w, cx| {
                this.handle_theme_editor_event(ThemeEditorEvent::SelectTheme(id.clone()), w, cx);
            }))
            .theme(theme.clone())
            .density(density);
        if entry.is_read_only() {
            btn = btn.icon("lock");
        }

        theme_list = theme_list.child(
            Row::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .child(div().flex_1().min_w_0().overflow_hidden().child(btn))
                .child(sw_row),
        );
    }

    let quick_actions = Row::new()
        .wrap()
        .gap_small()
        .theme(theme.clone())
        .child(
            Button::new(if is_read_only { "Save Copy" } else { "Save" })
                .id("insp-save")
                .compact()
                .icon("device-floppy")
                .primary()
                .on_click(bind0(cx, |this, w, cx| {
                    this.handle_theme_editor_event(ThemeEditorEvent::Save, w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("copy")
                .id("insp-dup")
                .compact()
                .tooltip("Duplicate to user theme")
                .on_click(bind0(cx, |this, w, cx| {
                    this.handle_theme_editor_event(ThemeEditorEvent::Duplicate, w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("refresh")
                .id("insp-reload")
                .compact()
                .tooltip("Reload catalog from disk")
                .on_click(bind0(cx, |this, w, cx| {
                    this.handle_theme_editor_event(ThemeEditorEvent::Reload, w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Full Editor")
                .id("insp-full-editor")
                .compact()
                .icon("palette")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.active_story = StoryId::ThemeEditor;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let accent_row = SwatchGrid::accent_palette("insp-acc", theme.accent)
        .on_select(bind(cx, |this, c: Color, w, cx| {
            this.handle_theme_editor_event(ThemeEditorEvent::SetAccent(c), w, cx);
        }))
        .theme(theme.clone())
        .density(density);

    let frame_banner = if violations.is_empty() {
        Row::new()
            .fill()
            .justify_between()
            .theme(theme.clone())
            .child(
                Badge::new("Nested Curves OK")
                    .icon("check")
                    .color(theme.status.success)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Text::new(format!(
                    "S {:.0} · M {:.0} · L {:.0}",
                    theme.frame.small.radius, theme.frame.medium.radius, theme.frame.large.radius
                ))
                .xs()
                .mono()
                .muted()
                .theme(theme.clone()),
            )
            .into_any_element()
    } else {
        let msg = violations
            .first()
            .map(ToString::to_string)
            .unwrap_or_default();
        Column::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .child(
                Row::new()
                    .gap_medium()
                    .theme(theme.clone())
                    .child(
                        Icon::new("alert-triangle")
                            .size(px(sizes.icon_small))
                            .color(theme.status.warning)
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new("Nested Curves broken")
                            .sm()
                            .semibold()
                            .color(theme.status.warning)
                            .theme(theme.clone()),
                    ),
            )
            .child(Text::new(msg).xs().muted().theme(theme.clone()))
            .child(
                Button::new("Auto-Fix (R_outer = R_inner + pad)")
                    .id("insp-fix-curves")
                    .compact()
                    .primary()
                    .fill()
                    .on_click(bind0(cx, |this, w, cx| {
                        this.handle_theme_editor_event(ThemeEditorEvent::AutoFixFrame, w, cx);
                    }))
                    .theme(theme.clone())
                    .density(density),
            )
            .into_any_element()
    };

    // Global Frame System: ONLY the 4 rule inputs (auto-derives Medium & Large radii)
    let frame_section = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Text::new("Global Frame System")
                        .sm()
                        .semibold()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(Text::new("Shared").xs().muted().theme(theme.clone())),
        )
        .child(frame_banner)
        .child(
            Slider::new("insp-sr", rules.small_radius, 0.0..=16.0)
                .label("Small radius")
                .unit("px")
                .precision(0)
                .on_change(bind(cx, move |this, v: f32, w, cx| {
                    let mut next = rules;
                    next.small_radius = v.round();
                    this.handle_theme_editor_event(ThemeEditorEvent::SetFrameRules(next), w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-mp", rules.medium_padding, 0.0..=12.0)
                .label("Medium padding / gap")
                .unit("px")
                .precision(0)
                .on_change(bind(cx, move |this, v: f32, w, cx| {
                    let mut next = rules;
                    next.medium_padding = v.round();
                    this.handle_theme_editor_event(ThemeEditorEvent::SetFrameRules(next), w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-lp", rules.large_padding, 0.0..=20.0)
                .label("Large padding / gap")
                .unit("px")
                .precision(0)
                .on_change(bind(cx, move |this, v: f32, w, cx| {
                    let mut next = rules;
                    next.large_padding = v.round();
                    this.handle_theme_editor_event(ThemeEditorEvent::SetFrameRules(next), w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-rmin", rules.radius_min, 0.0..=8.0)
                .label("Min radius floor")
                .unit("px")
                .precision(0)
                .on_change(bind(cx, move |this, v: f32, w, cx| {
                    let mut next = rules;
                    next.radius_min = v.round();
                    this.handle_theme_editor_event(ThemeEditorEvent::SetFrameRules(next), w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        );

    let surface_section = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Surfaces, Blur & Shadows")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(
            Slider::new("insp-panel-op", theme.panel.opacity, 0.3..=1.0)
                .label("panel.opacity")
                .precision(2)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    let rounded = (v * 100.0).round() / 100.0;
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "panel.opacity".into(),
                            value: TokenValue::Number(rounded),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-panel-blur", theme.panel.blur, 0.0..=40.0)
                .label("panel.blur (fallback)")
                .unit("px")
                .precision(0)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "panel.blur".into(),
                            value: TokenValue::Number(v.round()),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Text::new("Translucent surface fallback; real backdrop blur in Phase 2–3.")
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .child(
            Slider::new("insp-sh-op", theme.panel_shadow_opacity, 0.0..=0.8)
                .label("panel_shadow_opacity")
                .precision(2)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    let rounded = (v * 100.0).round() / 100.0;
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "panel_shadow_opacity".into(),
                            value: TokenValue::Number(rounded),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Text::new("Touch Density (44px)")
                        .sm()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Switch::new("insp-touch", density == Density::Touch)
                        .on_toggle(bind(cx, |this, on, _, cx| {
                            this.state.density_override =
                                Some(if on { Density::Touch } else { Density::Desktop });
                            this.sync_theme_global(cx);
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let motion_section = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Motion Tokens")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(
            Slider::new("insp-motion-fast", theme.motion.fast, 0.0..=400.0)
                .label("motion.fast")
                .unit("ms")
                .precision(0)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "motion.fast".into(),
                            value: TokenValue::Number(v.round()),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-motion-base", theme.motion.base, 0.0..=600.0)
                .label("motion.base")
                .unit("ms")
                .precision(0)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "motion.base".into(),
                            value: TokenValue::Number(v.round()),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("insp-motion-slow", theme.motion.slow, 0.0..=800.0)
                .label("motion.slow")
                .unit("ms")
                .precision(0)
                .on_change(bind(cx, |this, v: f32, w, cx| {
                    this.handle_theme_editor_event(
                        ThemeEditorEvent::SetToken {
                            path: "motion.slow".into(),
                            value: TokenValue::Number(v.round()),
                        },
                        w,
                        cx,
                    );
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Text::new("Reduce Motion")
                        .sm()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Switch::new(
                        "insp-reduce-motion",
                        app.state.motion_preference == MotionPreference::Reduced,
                    )
                    .on_toggle(bind(cx, |this, on, _, cx| {
                        let pref = if on {
                            MotionPreference::Reduced
                        } else {
                            MotionPreference::System
                        };
                        this.state.motion_preference = pref;
                        this.state.settings_props.motion_preference = pref;
                        apply_motion_preference(cx, pref);
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        );

    let header = Frame::medium()
        .transparent()
        .row()
        .align_center()
        .justify_between()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_medium()
                .theme(theme.clone())
                .child(
                    Icon::new("palette")
                        .size(px(sizes.icon))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Theme Inspector")
                        .md()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                ),
        )
        .child(
            Button::new("Reset")
                .id("insp-reset")
                .compact()
                .disabled(!app.state.theme_is_dirty && app.state.density_override.is_none())
                .on_click(bind0(cx, |this, w, cx| {
                    this.state.density_override = None;
                    this.handle_theme_editor_event(ThemeEditorEvent::ResetTheme, w, cx);
                }))
                .theme(theme.clone())
                .density(density),
        );

    let scroll_body = div()
        .id("inspector-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(theme.frame.gap(FrameTier::Large)))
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
                        .theme(theme.clone())
                        .child(Text::new("Themes").sm().muted().theme(theme.clone()))
                        .child(
                            Badge::new(if is_read_only { "Built-in" } else { "User" })
                                .icon(if is_read_only { "lock" } else { "edit" })
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(theme_list)
                .child(quick_actions)
                .child(
                    Row::new()
                        .fill()
                        .justify_between()
                        .theme(theme.clone())
                        .child(Text::new("Accent (27)").sm().muted().theme(theme.clone()))
                        .child(
                            ColorPicker::new("insp-accent-picker", theme.accent)
                                .compact()
                                .show_hex(true)
                                .open(app.state.inspector_picker_open)
                                .custom_colors(app.state.ctrl_saved_colors.clone())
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
                                .on_toggle_open(bind0(cx, |this, _, cx| {
                                    this.state.inspector_picker_open =
                                        !this.state.inspector_picker_open;
                                    cx.notify();
                                }))
                                .on_close(bind0(cx, |this, _, cx| {
                                    if this.state.inspector_picker_open {
                                        this.state.inspector_picker_open = false;
                                        cx.notify();
                                    }
                                }))
                                .on_change(bind(cx, |this, c: Color, w, cx| {
                                    this.handle_theme_editor_event(
                                        ThemeEditorEvent::SetAccent(c),
                                        w,
                                        cx,
                                    );
                                }))
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(accent_row),
        )
        .child(frame_section)
        .child(surface_section)
        .child(motion_section);

    Frame::large()
        .surface(SurfaceKind::Panel)
        .elevation(Elevation::Dock)
        .width(px(296.0))
        .fill_height()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(Divider::horizontal().theme(theme.clone()))
        .child(scroll_body)
}
