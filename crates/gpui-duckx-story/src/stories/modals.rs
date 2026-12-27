//! Dedicated stories for `gpui-duckx-desktop` modals & floating panels:
//! `ThemeEditor`, `SettingsModal`, `AssetsPanel`, and `FindModal`.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};
use gpui_duckx::{
    AssetEntry, AssetsPanel, AssetsReopenButton, Badge, Button, Column, Elevation, FindModal,
    Frame, FrameTier, ModalGeometry, Row, SettingsModal, SurfaceKind, Text, TextInput, ThemeEditor,
    ThemeEditorEvent, to_hsla,
};

use crate::state::{FloatingOverlayKind, StoryId, StoryState};
use crate::stories::{bind, bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

pub fn render_theme_editor(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let editor = ThemeEditor::new(app.state.theme_editor_props())
        .body_height(px(540.0))
        .on_event(bind(cx, |this, ev: ThemeEditorEvent, w, cx| {
            this.handle_theme_editor_event(ev, w, cx);
        }))
        .theme(theme.clone())
        .density(density);

    // Live Preview Strip: verifies surface translucency/blur fallback, buttons, inputs,
    // elevation shadows, and Global Frame System radii right below the editor.
    let preview_strip = Row::new()
        .fill()
        .wrap()
        .align_center(false)
        .gap_large()
        .theme(theme.clone())
        .child(
            Frame::large()
                .surface(SurfaceKind::Panel)
                .elevation(Elevation::Dock)
                .width(px(280.0))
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
                            Row::new()
                                .fill()
                                .justify_between()
                                .theme(theme.clone())
                                .child(
                                    Text::new("Translucent Panel")
                                        .sm()
                                        .semibold()
                                        .primary()
                                        .theme(theme.clone()),
                                )
                                .child(
                                    Badge::new(format!(
                                        "op {:.2} · blur {:.0}",
                                        theme.panel.opacity, theme.panel.blur
                                    ))
                                    .mono()
                                    .filled(true)
                                    .theme(theme.clone())
                                    .density(density),
                                ),
                        )
                        .child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .child(
                                    Button::new("Primary")
                                        .id("te-prev-btn-pri")
                                        .compact()
                                        .primary()
                                        .theme(theme.clone())
                                        .density(density),
                                )
                                .child(
                                    Button::new("Secondary")
                                        .id("te-prev-btn-sec")
                                        .compact()
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        )
                        .child(
                            TextInput::new("te-prev-input", "Live input tokens")
                                .compact()
                                .icon("palette")
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .child(
            Frame::large()
                .surface(SurfaceKind::Floating)
                .elevation(Elevation::Floating)
                .width(px(260.0))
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
                            Text::new(format!(
                                "Global Frame: L {:.0} · M {:.0} · S {:.0}",
                                theme.frame.radius(FrameTier::Large),
                                theme.frame.radius(FrameTier::Medium),
                                theme.frame.radius(FrameTier::Small),
                            ))
                            .xs()
                            .mono()
                            .primary()
                            .theme(theme.clone()),
                        )
                        .child(
                            Text::new(format!(
                                "Shadow opacity {:.2} · Floating ({:.0}, {:.0}, blur {:.0})",
                                theme.panel_shadow_opacity,
                                theme.shadow.floating_x,
                                theme.shadow.floating_y,
                                theme.shadow.floating_blur,
                            ))
                            .xs()
                            .mono()
                            .muted()
                            .theme(theme.clone()),
                        ),
                ),
        );

    vec![
        component_header_card(StoryId::ThemeEditor, app, cx),
        editor.into_any_element(),
        section_card(
            "Live Theme Preview Strip",
            "Translucent surface fallback, controls, elevation shadow & Global Frame System radii",
            theme,
            density,
            preview_strip,
        ),
    ]
}

pub fn build_settings_modal_widget(
    geometry: ModalGeometry,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    on_geometry: impl Fn(&mut StoryApp, ModalGeometry, &mut Window, &mut Context<StoryApp>) + 'static,
    on_close: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
) -> SettingsModal {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    SettingsModal::new(app.state.settings_modal_props())
        .floating(geometry)
        .on_geometry_change(bind(cx, on_geometry))
        .on_close(bind0(cx, on_close))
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
        .on_toggle_topbar_recent(bind(cx, |this, on, _, cx| {
            this.state.settings_props.topbar_recent_enabled = on;
            cx.notify();
        }))
        .on_bento_gap(bind(cx, |this, v: f32, _, cx| {
            this.state.settings_props.bento_gap = v.round();
            cx.notify();
        }))
        .on_motion_preference(bind(cx, |this, pref, _, cx| {
            this.state.motion_preference = pref;
            this.state.settings_props.motion_preference = pref;
            gpui_duckx::apply_motion_preference(cx, pref);
            cx.notify();
        }))
        .on_camera_smoothness(bind(cx, |this, value, _, cx| {
            this.state.settings_props.camera_smoothness = value;
            cx.notify();
        }))
        .on_theme_event(bind(cx, |this, ev, w, cx| {
            this.handle_theme_editor_event(ev, w, cx);
        }))
        .on_ai_provider_event(bind(cx, |this, ev, w, cx| {
            this.handle_ai_provider_event(ev, w, cx);
        }))
        .on_models_plugins_event(bind(cx, |this, ev, _, cx| match ev {
            gpui_duckx::ModelsPluginsEvent::SelectSection(sec) => {
                this.state.settings_props.models_plugins.active_section = sec;
                cx.notify();
            }
            gpui_duckx::ModelsPluginsEvent::SelectAddonsSection(sec) => {
                this.state
                    .settings_props
                    .models_plugins
                    .active_addons_section = sec;
                cx.notify();
            }
            _ => {}
        }))
        .theme(theme.clone())
        .density(density)
}

pub fn build_find_modal_widget(
    geometry: ModalGeometry,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    on_geometry: impl Fn(&mut StoryApp, ModalGeometry, &mut Window, &mut Context<StoryApp>) + 'static,
    on_close: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
) -> FindModal {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    FindModal::new(app.state.find_query.clone(), app.state.find_match_ix, 12)
        .focus_handle(app.state.find_focus.clone())
        .floating(geometry)
        .on_geometry_change(bind(cx, on_geometry))
        .on_close(bind0(cx, on_close))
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
        .density(density)
}

fn floating_modal_controls_bar(
    id_prefix: &'static str,
    geom: ModalGeometry,
    popped_out: bool,
    overlay_kind: FloatingOverlayKind,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    on_reset: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_medium()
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
            Row::new()
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Button::new("Reset")
                        .id(SharedString::from(format!("{id_prefix}-reset")))
                        .compact()
                        .icon("refresh")
                        .on_click(bind0(cx, on_reset))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new(if popped_out {
                        "Dock to Stage"
                    } else {
                        "Pop Out to Window"
                    })
                    .id(SharedString::from(format!("{id_prefix}-popout")))
                    .compact()
                    .primary()
                    .icon("external-link")
                    .on_click(bind0(cx, move |this, window, cx| {
                        if this.state.floating_overlay_kind == Some(overlay_kind) {
                            this.state.floating_overlay_kind = None;
                        } else {
                            let vp = window.viewport_size();
                            this.state.floating_overlay_kind = Some(overlay_kind);
                            this.state.floating_overlay_geometry = match overlay_kind {
                                FloatingOverlayKind::Settings => {
                                    SettingsModal::default_geometry(vp)
                                }
                                FloatingOverlayKind::Find => FindModal::default_geometry(vp),
                                FloatingOverlayKind::Generic => {
                                    StoryState::default_modal_demo_geometry()
                                }
                            };
                        }
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .into_any_element()
}

struct FloatingStageSpec {
    id_prefix: &'static str,
    stage_height: gpui::Pixels,
    is_open: bool,
    popped_out: bool,
    reopen_label: &'static str,
    reopen_icon: &'static str,
}

fn floating_modal_stage(
    spec: FloatingStageSpec,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
    on_reopen: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
    modal_el: impl IntoElement,
) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let medium_r = px(theme.frame.radius(FrameTier::Medium));

    let mut stage = div()
        .relative()
        .w_full()
        .h(spec.stage_height)
        .rounded(medium_r)
        .bg(to_hsla(theme.canvas.bg))
        .border_1()
        .border_color(to_hsla(theme.border))
        .overflow_hidden();

    if spec.popped_out {
        stage = stage.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Button::new("Popped Out — Return to Stage")
                        .id(SharedString::from(format!("{}-return", spec.id_prefix)))
                        .primary()
                        .icon(spec.reopen_icon)
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.floating_overlay_kind = None;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );
    } else if !spec.is_open {
        stage = stage.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Button::new(spec.reopen_label)
                        .id(SharedString::from(format!("{}-reopen", spec.id_prefix)))
                        .primary()
                        .icon(spec.reopen_icon)
                        .on_click(bind0(cx, on_reopen))
                        .theme(theme.clone())
                        .density(density),
                ),
        );
    } else {
        stage = stage.child(modal_el);
    }

    stage.into_any_element()
}

pub fn render_settings_modal(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let geom = app.state.settings_modal_geometry;
    let popped_out = app.state.floating_overlay_kind == Some(FloatingOverlayKind::Settings);

    let controls = floating_modal_controls_bar(
        "settings-stage",
        geom,
        popped_out,
        FloatingOverlayKind::Settings,
        app,
        cx,
        |this, _, cx| {
            this.state.settings_modal_geometry = StoryState::default_settings_modal_geometry();
            this.state.settings_modal_open = true;
            cx.notify();
        },
    );

    let settings = build_settings_modal_widget(
        geom,
        app,
        cx,
        |this, g, _, cx| {
            this.state.settings_modal_geometry = g;
            cx.notify();
        },
        |this, _, cx| {
            this.state.settings_modal_open = false;
            cx.notify();
        },
    );

    let stage = floating_modal_stage(
        FloatingStageSpec {
            id_prefix: "settings-stage",
            stage_height: px(620.0),
            is_open: app.state.settings_modal_open,
            popped_out,
            reopen_label: "Reopen SettingsModal",
            reopen_icon: "settings",
        },
        app,
        cx,
        |this, _, cx| {
            this.state.settings_modal_open = true;
            cx.notify();
        },
        settings,
    );

    vec![
        component_header_card(StoryId::SettingsModal, app, cx),
        section_card_controls(
            "Floating Settings Controls",
            "Drag header to move · drag edges/corners to resize · or pop out to window",
            theme,
            density,
            controls,
        ),
        section_card(
            "SettingsModal (Floating & Resizable)",
            "General, Appearance, AI (Providers / Models & VRAM / Tools & Presets), Add-ons, Shortcuts & About",
            theme,
            density,
            stage,
        ),
    ]
}

pub fn render_assets_panel(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let assets = AssetsPanel::new(app.state.assets_tab)
        .height(px(560.0))
        .items([
            AssetEntry::new("banner", "Hero Banner.png"),
            AssetEntry::new("palette", "Palette Ref.webp").icon("photo"),
        ])
        .object_rows([
            ("Name", "Hero Banner.png"),
            ("Type", "Image"),
            ("Format", "PNG · 8-bit"),
            ("Size", "1920 × 1080"),
            ("Channels", "5 ch (RGBA + 1)"),
        ])
        .object_tags(["R", "G", "B", "A", "Roughness"])
        .on_tab(bind(cx, |this, tab, _, cx| {
            this.state.assets_tab = tab;
            cx.notify();
        }))
        .on_close(bind0(cx, |this, _, cx| {
            this.state.assets_open = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let reopen = AssetsReopenButton::new()
        .on_click(bind0(cx, |this, _, cx| {
            this.state.assets_open = true;
            this.state.assets_tab = gpui_duckx::AssetsTab::Assets;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let stage = if app.state.assets_open {
        assets.into_any_element()
    } else {
        div()
            .h(px(560.0))
            .flex()
            .items_center()
            .justify_end()
            .child(reopen)
            .into_any_element()
    };

    let body = Column::new()
        .fill()
        .align_center()
        .gap_large()
        .theme(theme.clone())
        .child(stage);

    vec![
        component_header_card(StoryId::AssetsPanel, app, cx),
        section_card(
            "AssetsPanel",
            "Object Info card, Assets / SVG / PNG / Emoji tabs, and the scan-cube reopen button",
            theme,
            density,
            body,
        ),
    ]
}

pub fn render_find_modal(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let geom = app.state.find_modal_geometry;
    let popped_out = app.state.floating_overlay_kind == Some(FloatingOverlayKind::Find);

    let controls = floating_modal_controls_bar(
        "find-stage",
        geom,
        popped_out,
        FloatingOverlayKind::Find,
        app,
        cx,
        |this, _, cx| {
            this.state.find_modal_geometry = StoryState::default_find_modal_geometry();
            this.state.find_modal_open = true;
            cx.notify();
        },
    );

    let find = build_find_modal_widget(
        geom,
        app,
        cx,
        |this, g, _, cx| {
            this.state.find_modal_geometry = g;
            cx.notify();
        },
        |this, _, cx| {
            this.state.find_modal_open = false;
            cx.notify();
        },
    );

    let stage = floating_modal_stage(
        FloatingStageSpec {
            id_prefix: "find-stage",
            stage_height: px(320.0),
            is_open: app.state.find_modal_open,
            popped_out,
            reopen_label: "Reopen FindModal",
            reopen_icon: "search",
        },
        app,
        cx,
        |this, _, cx| {
            this.state.find_modal_open = true;
            cx.notify();
        },
        find,
    );

    vec![
        component_header_card(StoryId::FindModal, app, cx),
        section_card_controls(
            "Floating Find Controls",
            "Drag header to move · drag edges/corners to resize · or pop out to window",
            theme,
            density,
            controls,
        ),
        section_card(
            "FindModal (360 × 132 default, Floating & Resizable)",
            "Type in search input, step matches with ▲ / ▼, and drag/resize over the stage",
            theme,
            density,
            stage,
        ),
    ]
}
