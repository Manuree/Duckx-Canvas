//! Stories for foundational primitives: `Frame`, `Layout`, `Text`, and `Icon`.

use gpui::{
    AnyElement, Context, InteractiveElement, MouseButton, ParentElement, SharedString, Styled, div,
    px,
};
use gpui_duckx::{
    Badge, Button, Color, Column, Divider, Elevation, Frame, FrameTier, Icon, IconSize,
    IconVariant, Row, SegmentedControl, SegmentedOption, SurfaceKind, Switch, Text, TextSize,
    to_hsla,
};

use crate::state::StoryId;
use crate::stories::{
    bind, bind0, component_header_card, copy_to_clipboard, section_card, section_card_controls,
};
use crate::story_shell::StoryApp;

pub fn render_frame(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();

    let surface_options = [
        ("Panel", SurfaceKind::Panel),
        ("Floating", SurfaceKind::Floating),
        ("Modal", SurfaceKind::Modal),
        ("Toolbar", SurfaceKind::Toolbar),
        ("Field", SurfaceKind::Field),
        ("Transparent", SurfaceKind::Transparent),
    ];
    let selected_surface = surface_options
        .get(app.state.frame_surface_ix)
        .map(|(_, s)| *s)
        .unwrap_or(SurfaceKind::Panel);

    let elev_options = [
        ("Dock", Elevation::Dock),
        ("Floating", Elevation::Floating),
        ("Modal", Elevation::Modal),
    ];
    let selected_elev = elev_options
        .get(app.state.frame_elev_ix)
        .map(|(_, e)| *e)
        .unwrap_or(Elevation::Floating);

    let playground_controls = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Frame::medium()
                .transparent()
                .row()
                .wrap()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Switch::new("frame-vis", app.state.frame_visible)
                        .label("visible()")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.frame_visible = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Switch::new("frame-brd", app.state.frame_bordered)
                        .label("bordered()")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.frame_bordered = v;
                            cx.notify();
                        }))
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
                    SegmentedControl::new(
                        "frame-surf-seg",
                        surface_options
                            .iter()
                            .map(|(l, _)| SegmentedOption::new(*l))
                            .collect(),
                        app.state.frame_surface_ix,
                    )
                    .on_select(bind(cx, |this, ix, _, cx| {
                        this.state.frame_surface_ix = ix;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                )
                .child(
                    SegmentedControl::new(
                        "frame-elev-seg",
                        elev_options
                            .iter()
                            .map(|(l, _)| SegmentedOption::new(*l))
                            .collect(),
                        app.state.frame_elev_ix,
                    )
                    .on_select(bind(cx, |this, ix, _, cx| {
                        this.state.frame_elev_ix = ix;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Frame::large()
                .surface(selected_surface)
                .elevation(selected_elev)
                .visible(app.state.frame_visible)
                .bordered(app.state.frame_bordered)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Frame::medium()
                        .transparent()
                        .row()
                        .align_center()
                        .justify_between()
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Interactive Frame / Island Preview")
                                .md()
                                .semibold()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Badge::new(format!("{:?} · {:?}", selected_surface, selected_elev))
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(
                    Frame::medium()
                        .surface(SurfaceKind::Field)
                        .bordered(true)
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Nested Medium container inside Large Frame")
                                .sm()
                                .secondary()
                                .theme(theme.clone()),
                        ),
                ),
        );

    // Visualized Nested Frame System (Large -> Medium -> Small)
    let small_box = Frame::small()
        .surface(SurfaceKind::Floating)
        .bordered(true)
        .row()
        .align_center()
        .theme(theme.clone())
        .density(density)
        .child(
            div()
                .px(px(sizes.inset_x))
                .h(px(sizes.pill))
                .flex()
                .items_center()
                .child(
                    Text::new(format!(
                        "Small Frame · R={:.0}px · gap={:.0}px",
                        theme.frame.radius(FrameTier::Small),
                        theme.frame.gap(FrameTier::Small)
                    ))
                    .sm()
                    .mono()
                    .primary()
                    .theme(theme.clone()),
                ),
        );

    let medium_box = Frame::medium()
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
                    Text::new(format!(
                        "Medium Frame · R={:.0}px · pad/gap={:.0}px",
                        theme.frame.radius(FrameTier::Medium),
                        theme.frame.padding(FrameTier::Medium)
                    ))
                    .sm()
                    .mono()
                    .secondary()
                    .theme(theme.clone()),
                )
                .child(
                    Badge::new("No tier skipping")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(small_box);

    let frame_visual = Frame::large()
        .surface(SurfaceKind::Panel)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .transparent()
                .row()
                .align_center()
                .justify_between()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(format!(
                        "Large Frame · R={:.0}px · pad/gap={:.0}px",
                        theme.frame.radius(FrameTier::Large),
                        theme.frame.padding(FrameTier::Large)
                    ))
                    .md()
                    .mono()
                    .semibold()
                    .primary()
                    .theme(theme.clone()),
                )
                .child(
                    Badge::new(if theme.frame.is_valid() {
                        "R_outer = R_inner + padding ✓"
                    } else {
                        "Curve mismatch!"
                    })
                    .color(if theme.frame.is_valid() {
                        theme.status.success
                    } else {
                        theme.status.warning
                    })
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(medium_box);

    let mut elev_row = Row::new().fill().gap_large().theme(theme.clone());
    for (label, elev, spec) in [
        ("Dock", Elevation::Dock, theme.shadow(Elevation::Dock)),
        (
            "Floating",
            Elevation::Floating,
            theme.shadow(Elevation::Floating),
        ),
        ("Modal", Elevation::Modal, theme.shadow(Elevation::Modal)),
    ] {
        elev_row = elev_row.child(
            div().flex_1().child(
                Frame::large()
                    .surface(match elev {
                        Elevation::Dock => SurfaceKind::Panel,
                        Elevation::Floating => SurfaceKind::Floating,
                        Elevation::Modal => SurfaceKind::Modal,
                    })
                    .elevation(elev)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(label)
                            .md()
                            .semibold()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new(format!(
                            "offset ({:.0}, {:.0}) · blur {:.0}",
                            spec.x, spec.y, spec.blur
                        ))
                        .xs()
                        .mono()
                        .muted()
                        .theme(theme.clone()),
                    ),
            ),
        );
    }

    vec![
        component_header_card(StoryId::Frame, app, cx),
        section_card(
            "Interactive Frame / Island Playground",
            "Toggle visible(), bordered(), SurfaceKind, and Elevation",
            theme,
            density,
            playground_controls,
        ),
        section_card(
            "Nested Curves Visualizer",
            "Large → Medium → Small · gap = container padding",
            theme,
            density,
            frame_visual,
        ),
        section_card(
            "Elevation Tiers",
            "Shadow tokens driven by theme.panel_shadow_opacity",
            theme,
            density,
            elev_row,
        ),
    ]
}

pub fn render_layout(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let row_demo = Frame::medium()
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
                    Row::new()
                        .gap_large()
                        .theme(theme.clone())
                        .child(Badge::new("Left 1").theme(theme.clone()).density(density))
                        .child(Badge::new("Left 2").theme(theme.clone()).density(density)),
                )
                .child(
                    Badge::new("justify_between() Right")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Badge::new("Wrapped Row Item A")
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new("Wrapped Row Item B")
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new("Wrapped Row Item C")
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let col_div_demo = Row::new()
        .fill()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Column::new()
                            .fill()
                            .gap_large()
                            .theme(theme.clone())
                            .child(
                                Text::new("Column Header")
                                    .md()
                                    .semibold()
                                    .primary()
                                    .theme(theme.clone()),
                            )
                            .child(Divider::horizontal().theme(theme.clone()))
                            .child(
                                Text::new("Column child 1")
                                    .sm()
                                    .secondary()
                                    .theme(theme.clone()),
                            )
                            .child(
                                Text::new("Column child 2")
                                    .sm()
                                    .muted()
                                    .theme(theme.clone()),
                            ),
                    ),
            ),
        )
        .child(Divider::vertical().length(px(92.0)).theme(theme.clone()))
        .child(
            div().flex_1().child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Column::new()
                            .fill()
                            .align_center()
                            .gap_large()
                            .theme(theme.clone())
                            .child(
                                Text::new("Centered Column")
                                    .md()
                                    .semibold()
                                    .primary()
                                    .theme(theme.clone()),
                            )
                            .child(Divider::horizontal().length(px(120.0)).theme(theme.clone()))
                            .child(
                                Badge::new("Centered Child")
                                    .filled(true)
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    ),
            ),
        );

    vec![
        component_header_card(StoryId::Layout, app, cx),
        section_card(
            "Row & Divider::horizontal",
            "Flex row helpers with gap, fill, justify_between, wrap",
            theme,
            density,
            row_demo,
        ),
        section_card(
            "Column & Divider::vertical",
            "Vertical flex stacks separated by fixed or full-height dividers",
            theme,
            density,
            col_div_demo,
        ),
    ]
}

pub fn render_text(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();

    let type_rows = [
        (TextSize::Xl, "xl", "16px — Modal / section headings"),
        (TextSize::Lg, "lg", "14px — Pill buttons & titles"),
        (TextSize::Base, "base", "13px — Body UI & list rows"),
        (TextSize::Md, "md", "12px — Snackbar & compact labels"),
        (TextSize::Sm, "sm", "11px — Section & token captions"),
        (TextSize::Xs, "xs", "10px — Compact badges & chips"),
    ];

    let mut type_list = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density);

    for (sz, tag, desc) in type_rows {
        type_list = type_list.child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Row::new()
                        .gap_large()
                        .theme(theme.clone())
                        .child(
                            div()
                                .w(px(56.0))
                                .child(Text::new(tag).xs().mono().active().theme(theme.clone())),
                        )
                        .child(Text::new(desc).size(sz).primary().theme(theme.clone())),
                )
                .child(
                    Text::new(format!("{:.0}px", theme.typography.size(sz)))
                        .xs()
                        .mono()
                        .muted()
                        .theme(theme.clone()),
                ),
        );
    }

    let tones_weights = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(Text::new("Primary").base().primary().theme(theme.clone()))
                .child(
                    Text::new("Secondary")
                        .base()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(Text::new("Muted").base().muted().theme(theme.clone()))
                .child(
                    Text::new("Active Accent")
                        .base()
                        .active()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Italic")
                        .base()
                        .italic()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Medium")
                        .base()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Semibold")
                        .base()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Bold")
                        .base()
                        .bold()
                        .primary()
                        .theme(theme.clone()),
                ),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Text::new("Monospace (CaskaydiaMono Nerd Font Mono): R_outer = R_inner + padding")
                .md()
                .mono()
                .secondary()
                .theme(theme.clone()),
        );

    let surfaces = [
        ("Canvas", theme.canvas.bg),
        ("Panel", theme.panel_surface().over(theme.canvas.bg)),
        ("Modal", theme.modal_surface().over(theme.canvas.bg)),
    ];
    let mut contrast_grid = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density);

    for (surf_name, bg) in surfaces {
        let p_ratio = Color::contrast_ratio(theme.text.primary, bg);
        let s_ratio = Color::contrast_ratio(theme.text.secondary, bg);
        let m_ratio = Color::contrast_ratio(theme.text.muted, bg);

        contrast_grid = contrast_grid.child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(
                            div()
                                .w(px(sizes.icon))
                                .h(px(sizes.icon))
                                .rounded(px(theme.frame.radius_min))
                                .bg(to_hsla(bg))
                                .border_1()
                                .border_color(to_hsla(theme.border)),
                        )
                        .child(
                            Text::new(surf_name)
                                .md()
                                .medium()
                                .primary()
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(
                            Badge::new(format!("Primary {p_ratio:.1}:1"))
                                .color(if p_ratio >= 4.5 {
                                    theme.status.success
                                } else {
                                    theme.status.error
                                })
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Badge::new(format!("Secondary {s_ratio:.1}:1"))
                                .color(if s_ratio >= 3.0 {
                                    theme.status.success
                                } else {
                                    theme.status.warning
                                })
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Badge::new(format!("Muted {m_ratio:.1}:1"))
                                .color(if m_ratio >= 3.0 {
                                    theme.status.info
                                } else {
                                    theme.status.warning
                                })
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        );
    }

    vec![
        component_header_card(StoryId::Text, app, cx),
        section_card(
            "Typography Scale",
            "Google Sans · Tokenized TextSize::Xs through TextSize::Xl",
            theme,
            density,
            type_list,
        ),
        section_card(
            "Weights, Tones & Monospace",
            "Primary · Secondary · Muted · Active · Italic · Mono",
            theme,
            density,
            tones_weights,
        ),
        section_card(
            "WCAG Contrast Audit",
            "Live contrast ratios update when switching themes",
            theme,
            density,
            contrast_grid,
        ),
    ]
}

pub fn render_icon(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let variant = if app.state.icon_filled {
        IconVariant::Filled
    } else {
        IconVariant::Outline
    };

    // Icons verified to exist in both outline/ and filled/
    let sample_icons: &[&str] = &[
        "sparkles",
        "star",
        "heart",
        "bolt",
        "palette",
        "pointer",
        "photo",
        "square",
        "circle",
        "bookmark",
        "folder",
        "link",
        "bell",
        "settings",
        "apps",
        "search",
        "copy",
        "check",
        "info-circle",
        "alert-triangle",
        "alert-circle",
        "trash",
        "lock",
        "eye",
        "tag",
        "layout-grid",
    ];

    let snippet = if app.state.icon_filled {
        format!("Icon::new(\"{}\").filled()", app.state.icon_selected_name)
    } else {
        format!("Icon::new(\"{}\")", app.state.icon_selected_name)
    };
    let snippet_to_copy = snippet.clone();

    let controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .justify_between()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Switch::new("icon-variant-sw", app.state.icon_filled)
                .label(if app.state.icon_filled {
                    "IconVariant::Filled"
                } else {
                    "IconVariant::Outline"
                })
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.icon_filled = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Row::new()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Icon::new(app.state.icon_selected_name.clone())
                        .variant(variant)
                        .size(px(sizes.icon_lg))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(snippet)
                        .md()
                        .mono()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Button::new("Copy Snippet")
                        .id("icon-copy-snippet")
                        .compact()
                        .icon("copy")
                        .on_click(bind0(cx, move |this, _, cx| {
                            copy_to_clipboard(this, snippet_to_copy.clone(), cx);
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let mut grid = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .fill_width()
        .theme(theme.clone())
        .density(density);

    let small_r = px(theme.frame.radius(FrameTier::Small));
    let hover_bg = to_hsla(theme.button_hover_bg());

    for &name in sample_icons {
        let selected = app.state.icon_selected_name.as_ref() == name;
        let icon_name: SharedString = name.into();
        grid = grid.child(
            div()
                .id(SharedString::from(format!("icon-cell-{name}")))
                .w(px(88.0))
                .h(px(64.0))
                .px(px(sizes.inset_x_compact))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(theme.frame.gap(FrameTier::Small)))
                .rounded(small_r)
                .bg(to_hsla(if selected {
                    theme.button_active_bg()
                } else {
                    theme.field.bg
                }))
                .border_1()
                .border_color(to_hsla(if selected {
                    theme.button.border_active
                } else {
                    theme.border
                }))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.state.icon_selected_name = icon_name.clone();
                        cx.notify();
                    }),
                )
                .child(
                    Icon::new(name)
                        .variant(variant)
                        .size(px(sizes.icon_lg))
                        .color(if selected {
                            theme.button.active_fg
                        } else {
                            theme.text.primary
                        })
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(name)
                        .xs()
                        .color(if selected {
                            theme.button.active_fg.opacity(0.82)
                        } else {
                            theme.text.muted
                        })
                        .truncate()
                        .theme(theme.clone()),
                ),
        );
    }

    let mut sizes_row = Row::new().wrap().gap_large().theme(theme.clone());
    for sz in [12.0_f32, 14.0, 16.0, 20.0, 24.0] {
        sizes_row = sizes_row.child(
            Column::new()
                .align_center()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Icon::new(app.state.icon_selected_name.clone())
                        .variant(variant)
                        .size(px(sz))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(format!("{sz:.0}px"))
                        .xs()
                        .mono()
                        .muted()
                        .theme(theme.clone()),
                ),
        );
    }

    let mut fill_row = Row::new().wrap().gap_large().theme(theme.clone());
    for (w, h, pad, sizing, caption) in [
        (
            40.0_f32,
            40.0_f32,
            4.0_f32,
            IconSize::Fill,
            "40×40 · p=4 · .fill()",
        ),
        (40.0, 40.0, 8.0, IconSize::Fill, "40×40 · p=8 · .fill()"),
        (
            40.0,
            40.0,
            4.0,
            IconSize::FillHeight,
            "40×40 · p=4 · .fill_height()",
        ),
        (
            64.0,
            36.0,
            6.0,
            IconSize::FillHeight,
            "64×36 · p=6 · .fill_height()",
        ),
        (
            36.0,
            48.0,
            6.0,
            IconSize::FillWidth,
            "36×48 · p=6 · .fill_width()",
        ),
    ] {
        fill_row = fill_row.child(
            Column::new()
                .align_center()
                .gap_small()
                .theme(theme.clone())
                .child(
                    div()
                        .w(px(w))
                        .h(px(h))
                        .p(px(pad))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(small_r)
                        .bg(to_hsla(theme.field.bg))
                        .border_1()
                        .border_color(to_hsla(theme.border))
                        .child(
                            Icon::new(app.state.icon_selected_name.clone())
                                .variant(variant)
                                .sizing(sizing)
                                .color(theme.accent)
                                .theme(theme.clone()),
                        ),
                )
                .child(Text::new(caption).xs().mono().muted().theme(theme.clone())),
        );
    }

    vec![
        component_header_card(StoryId::Icon, app, cx),
        section_card(
            "Tabler Icon Browser (Outline & Filled)",
            "Click any icon to inspect & copy its Rust call",
            theme,
            density,
            Column::new()
                .fill()
                .gap_large()
                .theme(theme.clone())
                .child(controls)
                .child(Divider::horizontal().theme(theme.clone()))
                .child(grid),
        ),
        section_card_controls(
            "Icon Sizes",
            "12px · 14px · 16px · 20px · 24px",
            theme,
            density,
            sizes_row,
        ),
        section_card_controls(
            "Fill Container (Padding-driven)",
            "Container size & padding drive icon scale — .fill() / .fill_height() / .fill_width()",
            theme,
            density,
            fill_row,
        ),
    ]
}
