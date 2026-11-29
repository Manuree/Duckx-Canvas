//! Story for `Button`: 3-tier `ButtonSize` scale (`Large` / `Medium` / `Small`),
//! all 5 `ButtonLayout`s across every `InteractionState`, and interactive playground.

use gpui::{AnyElement, Context, ParentElement, SharedString, Styled, div, px};
use gpui_duckx::{
    Badge, Button, ButtonLayout, ButtonSize, ButtonVariant, Column, Frame, FrameTier, IconVariant,
    InteractionState, Row, SurfaceKind, Text,
};

use crate::state::StoryId;
use crate::stories::{bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

pub fn render(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let dis = app.state.story_disabled;
    let drv = app.state.story_driven;

    // 1. 3-Tier Button Size Scale (Large · Medium · Small) across all 5 layouts
    let mut size_tiers = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density);

    for sz in [ButtonSize::Large, ButtonSize::Medium, ButtonSize::Small] {
        let tier_label = format!("{} · {:.0}px", sz.label(), sz.height(&sizes));
        let tag = sz.label();
        let row = Row::new()
            .fill()
            .wrap()
            .gap_large()
            .theme(theme.clone())
            .child(
                div().w(px(116.0)).flex_shrink_0().child(
                    Badge::new(tier_label)
                        .filled(sz == ButtonSize::Large)
                        .theme(theme.clone())
                        .density(density),
                ),
            )
            .child(
                Button::new(sz.label())
                    .id(SharedString::from(format!("sz-{tag}-pill")))
                    .size(sz)
                    .icon("sparkles")
                    .disabled(dis)
                    .driven(drv)
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::icon_square("copy")
                    .id(SharedString::from(format!("sz-{tag}-sq")))
                    .size(sz)
                    .disabled(dis)
                    .driven(drv)
                    .tooltip(format!("{tag} IconSquare"))
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::toolbar_icon("pointer")
                    .id(SharedString::from(format!("sz-{tag}-tb")))
                    .size(sz)
                    .selected(true)
                    .disabled(dis)
                    .driven(drv)
                    .tooltip(format!("{tag} Toolbar"))
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::list_row("Row", "8")
                    .id(SharedString::from(format!("sz-{tag}-row")))
                    .size(sz)
                    .width(px(120.0))
                    .disabled(dis)
                    .driven(drv)
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::tab_strip("Tab")
                    .id(SharedString::from(format!("sz-{tag}-tab")))
                    .size(sz)
                    .selected(true)
                    .disabled(dis)
                    .driven(drv)
                    .theme(theme.clone())
                    .density(density),
            );
        size_tiers = size_tiers.child(row);
    }

    // 2. Variants & Size Modifiers
    let variants = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            Button::new("Primary")
                .id("var-primary")
                .variant(ButtonVariant::Primary)
                .icon("check")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Secondary")
                .id("var-secondary")
                .variant(ButtonVariant::Secondary)
                .icon("palette")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Ghost")
                .id("var-ghost")
                .variant(ButtonVariant::Ghost)
                .icon("star")
                .icon_variant(IconVariant::Filled)
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Danger")
                .id("var-danger")
                .danger(true)
                .icon("trash")
                .disabled(dis)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Medium")
                .id("var-medium")
                .medium()
                .icon("adjustments-horizontal")
                .disabled(dis)
                .driven(drv)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Small Chip")
                .id("var-compact")
                .small()
                .icon("bolt")
                .selected(true)
                .disabled(dis)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("copy")
                .id("var-iconsq")
                .disabled(dis)
                .driven(drv)
                .tooltip("Large IconSquare")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("copy")
                .id("var-iconsq-medium")
                .medium()
                .disabled(dis)
                .driven(drv)
                .tooltip("Medium IconSquare")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::icon_square("copy")
                .id("var-iconsq-compact")
                .small()
                .disabled(dis)
                .driven(drv)
                .tooltip("Small IconSquare (.fill_height)")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::toolbar_icon("sparkles")
                .id("var-tb-pad4")
                .padding(px(4.0))
                .disabled(dis)
                .driven(drv)
                .tooltip("Toolbar padding(4px)")
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::toolbar_icon("pointer")
                .id("var-tb-medium-radius")
                .frame_tier(FrameTier::Medium)
                .selected(true)
                .disabled(dis)
                .driven(drv)
                .tooltip("Toolbar .frame_tier(Medium)")
                .theme(theme.clone())
                .density(density),
        );

    // 2. Interactive Playground
    let mut tb_group = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .row()
        .theme(theme.clone())
        .density(density);

    for (ix, (icon, label, sc)) in [
        ("pointer", "Select", "V"),
        ("square", "Rectangle", "R"),
        ("circle", "Ellipse", "E"),
        ("typography", "Text", "T"),
        ("pencil", "Draw", "N"),
    ]
    .into_iter()
    .enumerate()
    {
        tb_group = tb_group.child(
            Button::toolbar_icon(icon)
                .id(SharedString::from(format!("play-tb-{ix}")))
                .selected(app.state.btn_toolbar_ix == ix)
                .disabled(dis)
                .driven(drv)
                .tooltip(label)
                .tooltip_shortcut(sc)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.btn_toolbar_ix = ix;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    let mut list_col = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .width(px(220.0))
        .theme(theme.clone())
        .density(density);
    for (ix, (name, count)) in [
        ("Core Tokens", "16"),
        ("Buttons", "14"),
        ("Node Colors", "12"),
    ]
    .into_iter()
    .enumerate()
    {
        list_col = list_col.child(
            Button::list_row(name, count)
                .id(SharedString::from(format!("play-row-{ix}")))
                .selected(app.state.btn_row_ix == ix)
                .disabled(dis)
                .driven(drv)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.btn_row_ix = ix;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    let mut tab_bar = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .row()
        .theme(theme.clone())
        .density(density);
    for (ix, name) in ["General", "Appearance", "Shortcuts"]
        .into_iter()
        .enumerate()
    {
        tab_bar = tab_bar.child(
            Button::tab_strip(name)
                .id(SharedString::from(format!("play-tab-{ix}")))
                .selected(app.state.btn_tab_ix == ix)
                .disabled(dis)
                .driven(drv)
                .on_click(bind0(cx, move |this, _, cx| {
                    this.state.btn_tab_ix = ix;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    let interactive = Column::new()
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
                    Button::new(format!("Clicked {}×", app.state.btn_clicks))
                        .id("play-counter")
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
                    Button::new(if app.state.btn_toggle {
                        "Selected: On"
                    } else {
                        "Selected: Off"
                    })
                    .id("play-toggle")
                    .selected(app.state.btn_toggle)
                    .disabled(dis)
                    .driven(drv)
                    .icon("star")
                    .icon_variant(if app.state.btn_toggle {
                        IconVariant::Filled
                    } else {
                        IconVariant::Outline
                    })
                    .on_click(bind0(cx, |this, _, cx| {
                        this.state.btn_toggle = !this.state.btn_toggle;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                )
                .child(
                    Badge::new("Hover toolbar buttons for Tooltip")
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .wrap()
                .align_center(false)
                .gap_large()
                .theme(theme.clone())
                .child(tb_group)
                .child(list_col)
                .child(tab_bar),
        );

    // 3. State Matrix across all 5 layouts (Idle, Hover, Active, Disabled, Danger, Driven)
    let mut matrix = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density);

    let mut hdr = Row::new().fill().gap_large().theme(theme.clone()).child(
        div().w(px(100.0)).child(
            Text::new("Layout")
                .xs()
                .semibold()
                .muted()
                .theme(theme.clone()),
        ),
    );
    for state in InteractionState::ALL {
        hdr = hdr.child(
            div().flex_1().flex().justify_center().child(
                Text::new(state.label())
                    .xs()
                    .semibold()
                    .muted()
                    .theme(theme.clone()),
            ),
        );
    }
    matrix = matrix.child(hdr);

    for layout in ButtonLayout::ALL {
        let mut row = Row::new().fill().gap_large().theme(theme.clone()).child(
            div().w(px(100.0)).child(
                Text::new(layout.label())
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
            ),
        );

        for state in InteractionState::ALL {
            let id = SharedString::from(format!("mat-{}-{}", layout.label(), state.label()));
            let btn = match layout {
                ButtonLayout::Pill => Button::new("Action")
                    .id(id)
                    .icon("sparkles")
                    .force_state(Some(state)),
                ButtonLayout::IconSquare => {
                    Button::icon_square("copy").id(id).force_state(Some(state))
                }
                ButtonLayout::Toolbar => Button::toolbar_icon("pointer")
                    .id(id)
                    .force_state(Some(state)),
                ButtonLayout::ListRow => Button::list_row("Item", "8")
                    .id(id)
                    .width(px(118.0))
                    .force_state(Some(state)),
                ButtonLayout::TabStrip => Button::tab_strip("Tab").id(id).force_state(Some(state)),
            };
            row = row.child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(btn.theme(theme.clone()).density(density)),
            );
        }
        matrix = matrix.child(row);
    }

    vec![
        component_header_card(StoryId::Button, app, cx),
        section_card(
            "Button Sizes (Large · Medium · Small)",
            "Unified 3-tier height scale across all 5 ButtonLayouts (aligned within each tier)",
            theme,
            density,
            size_tiers,
        ),
        section_card(
            "Interactive Playground",
            "Click & hover live buttons, tooltips, list rows, and tabs",
            theme,
            density,
            interactive,
        ),
        section_card_controls(
            "Variants & Size Modifiers",
            "Layout and ButtonSize control geometry — colors come from theme.button",
            theme,
            density,
            variants,
        ),
        section_card(
            "Button State Matrix (5 × 6)",
            "All 5 ButtonLayouts (Large default) across Idle / Hover / Active / Disabled / Danger / Driven",
            theme,
            density,
            matrix,
        ),
    ]
}
