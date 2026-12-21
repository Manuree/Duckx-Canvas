//! Interactive Motion foundation story (tokens, easing curves, springs, enter helper, reduced motion).

use std::time::Duration;

use gpui::{
    AnimationExt as _, AnimationPhase, Context, ParentElement, SharedString, Styled,
    TimedTransformation, Transformation, Window, div, px, relative,
};
use gpui_duckx::{
    Badge, Button, Column, Elevation, Frame, FrameTier, Icon, MotionDuration, MotionPreference,
    PresencePhase, Row, SegmentedControl, SegmentedOption, SlideDirection, Snackbar, SnackbarKind,
    SpringPreset, SurfaceKind, Text, apply_motion_preference, ease_in_cubic, ease_in_out_cubic,
    ease_out_cubic, ease_out_quart, motion_duration, synced_loop_animation,
    system_prefers_reduced_motion, to_hsla, use_presence, with_enter_motion, with_presence_motion,
};

use crate::state::StoryId;
use crate::stories::{bind, bind0, component_header_card, section_card};
use crate::story_shell::StoryApp;

pub fn render(
    app: &StoryApp,
    window: &mut Window,
    cx: &mut Context<StoryApp>,
) -> Vec<gpui::AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let os_reduced = system_prefers_reduced_motion();
    let active_reduced = cx.reduce_motion();

    // 1. Reduced Motion & Preference
    let pref_section = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_medium()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .wrap()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Badge::new(if os_reduced {
                                "OS Reduced Motion: On"
                            } else {
                                "OS Reduced Motion: Off"
                            })
                            .icon(if os_reduced { "eye-off" } else { "activity" })
                            .color(if os_reduced {
                                theme.status.warning
                            } else {
                                theme.status.info
                            })
                            .filled(true)
                            .theme(theme.clone())
                            .density(density),
                        )
                        .child(
                            Badge::new(if active_reduced {
                                "GPUI reduce_motion: true"
                            } else {
                                "GPUI reduce_motion: false"
                            })
                            .icon("gauge")
                            .color(if active_reduced {
                                theme.status.warning
                            } else {
                                theme.status.success
                            })
                            .filled(true)
                            .mono()
                            .theme(theme.clone())
                            .density(density),
                        ),
                )
                .child(
                    SegmentedControl::new(
                        "motion-pref-seg",
                        MotionPreference::ALL
                            .iter()
                            .map(|p| SegmentedOption::new(p.label()))
                            .collect(),
                        app.state.motion_preference.index(),
                    )
                    .on_select(bind(cx, |this, ix, _, cx| {
                        if let Some(pref) = MotionPreference::from_index(ix) {
                            this.state.motion_preference = pref;
                            this.state.settings_props.motion_preference = pref;
                            apply_motion_preference(cx, pref);
                            cx.notify();
                        }
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Text::new(
                "System follows Windows SPI_GETCLIENTAREAANIMATION. Full forces animations on; Reduced jumps every animation straight to its settled state.",
            )
            .xs()
            .muted()
            .theme(theme.clone()),
        );

    // 2. Duration Tokens & Easing Curves
    let epoch = app.state.motion_replay_epoch;
    let mut easing_rows = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density);

    type CurveDemo = (&'static str, MotionDuration, fn(f32) -> f32);
    let curves: [CurveDemo; 4] = [
        ("ease_out_cubic", MotionDuration::Fast, ease_out_cubic),
        ("ease_in_cubic", MotionDuration::Base, ease_in_cubic),
        ("ease_in_out_cubic", MotionDuration::Base, ease_in_out_cubic),
        ("ease_out_quart", MotionDuration::Slow, ease_out_quart),
    ];

    for (name, tier, easing) in curves {
        let dur = motion_duration(theme, tier);
        let ms = theme.motion.ms(tier);
        let bar_id: SharedString = format!("motion-curve-{name}-{epoch}").into();
        let accent = to_hsla(theme.accent);
        let track_bg = to_hsla(theme.scrollbar.track);
        let r_min = px(theme.frame.radius_min);

        let track = div()
            .relative()
            .w_full()
            .h(px(sizes.slider_rail * 2.0))
            .rounded(r_min)
            .bg(track_bg)
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .rounded(r_min)
                    .bg(accent)
                    .with_animation(
                        bar_id,
                        gpui::Animation::new(dur).with_easing(easing),
                        |el, t| el.w(relative(t.clamp(0.0, 1.0))),
                    ),
            );

        easing_rows = easing_rows.child(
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
                        .density(density)
                        .child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .density(density)
                                .child(Text::new(name).sm().mono().primary().theme(theme.clone()))
                                .child(
                                    Badge::new(format!("{} · {:.0}ms", tier.label(), ms))
                                        .mono()
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        ),
                )
                .child(track),
        );
    }

    let duration_badges = Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Badge::new(format!("fast {:.0}ms", theme.motion.ms(MotionDuration::Fast)))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new(format!("base {:.0}ms", theme.motion.ms(MotionDuration::Base)))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new(format!("slow {:.0}ms", theme.motion.ms(MotionDuration::Slow)))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Button::new("Replay All")
                .id("motion-replay-curves")
                .compact()
                .primary()
                .icon("player-play")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.motion_replay_epoch =
                        this.state.motion_replay_epoch.wrapping_add(1);
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let easing_section = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(duration_badges)
        .child(easing_rows);

    // 3. Spring Presets (stateful — stable ElementIds preserve velocity on rapid retargeting)
    let spring_target = app.state.motion_spring_toggled;
    let mut spring_rows = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(if spring_target {
                        "Target: End (click rapidly to test mid-flight retargeting)"
                    } else {
                        "Target: Start (click rapidly to test mid-flight retargeting)"
                    })
                    .xs()
                    .muted()
                    .theme(theme.clone()),
                )
                .child(
                    Button::new("Toggle Target")
                        .id("motion-spring-toggle")
                        .compact()
                        .primary()
                        .icon("bolt")
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.motion_spring_toggled = !this.state.motion_spring_toggled;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    for preset in SpringPreset::ALL {
        let cfg = preset.config();
        let (_, zeta) = cfg.canonical();
        let spring_id: SharedString = format!("motion-spring-{}", preset.label()).into();
        let idle_color = theme.field.border;
        let active_color = theme.accent;
        let thumb_bg = to_hsla(theme.slider.thumb_bg);
        let track_bg = to_hsla(theme.scrollbar.track);
        let knob_size = sizes.slider_thumb;

        let track = div()
            .relative()
            .w_full()
            .h(px(knob_size + 4.0))
            .rounded_full()
            .bg(track_bg)
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .w(px(knob_size))
                    .h(px(knob_size))
                    .rounded_full()
                    .bg(thumb_bg)
                    .border_2()
                    .with_spring(spring_id, preset.animation(spring_target), move |el, phase: AnimationPhase| {
                        let p = phase.clamp(0.0..=1.0).0;
                        let border = idle_color.mix(active_color, p);
                        el.left(relative(p * 0.92)).border_color(to_hsla(border))
                    }),
            );

        spring_rows = spring_rows.child(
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
                        .density(density)
                        .child(
                            Text::new(preset.label())
                                .sm()
                                .semibold()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Badge::new(format!(
                                "k={:.0} c={:.0} ζ={zeta:.2}",
                                cfg.stiffness, cfg.damping
                            ))
                            .mono()
                            .theme(theme.clone())
                            .density(density),
                        ),
                )
                .child(track),
        );
    }

    // 4. Surface Enter Helper (`with_enter_motion`)
    let surface_epoch = app.state.motion_surface_epoch;
    let slide_dir = app.state.motion_slide_direction;

    let popover_preview = Frame::medium()
        .surface(SurfaceKind::Floating)
        .elevation(Elevation::Floating)
        .bordered(true)
        .width(px(200.0))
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
                    Icon::new("sparkles")
                        .size(px(sizes.icon_small))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Popover · Base")
                        .sm()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                ),
        )
        .child(
            Text::new("Fade + subtle slide")
                .xs()
                .muted()
                .theme(theme.clone()),
        );

    let modal_preview = Frame::large()
        .surface(SurfaceKind::Modal)
        .elevation(Elevation::Modal)
        .bordered(true)
        .width(px(220.0))
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .transparent()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Modal · Slow")
                        .sm()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Calm large-surface enter")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
        );

    let snackbar_preview = Snackbar::new(SnackbarKind::Info, "Snackbar · Base")
        .theme(theme.clone())
        .density(density);

    let enter_section = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_medium()
                .theme(theme.clone())
                .density(density)
                .child(
                    SegmentedControl::new(
                        "motion-slide-dir",
                        SlideDirection::ALL
                            .iter()
                            .map(|d| SegmentedOption::new(d.label()))
                            .collect(),
                        slide_dir.index(),
                    )
                    .on_select(bind(cx, |this, ix, _, cx| {
                        if let Some(dir) = SlideDirection::from_index(ix) {
                            this.state.motion_slide_direction = dir;
                            this.state.motion_surface_epoch =
                                this.state.motion_surface_epoch.wrapping_add(1);
                            cx.notify();
                        }
                    }))
                    .theme(theme.clone())
                    .density(density),
                )
                .child(
                    Button::new("Replay Enter")
                        .id("motion-replay-enter")
                        .compact()
                        .primary()
                        .icon("refresh")
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.motion_surface_epoch =
                                this.state.motion_surface_epoch.wrapping_add(1);
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .density(density)
                .child(with_enter_motion(
                    popover_preview,
                    SharedString::from(format!("motion-enter-pop-{surface_epoch}")),
                    theme,
                    MotionDuration::Base,
                    slide_dir,
                ))
                .child(with_enter_motion(
                    modal_preview,
                    SharedString::from(format!("motion-enter-modal-{surface_epoch}")),
                    theme,
                    MotionDuration::Slow,
                    slide_dir,
                ))
                .child(with_enter_motion(
                    snackbar_preview,
                    SharedString::from(format!("motion-enter-snack-{surface_epoch}")),
                    theme,
                    MotionDuration::Base,
                    slide_dir,
                )),
        );

    // 5. Synced Loop & SVG TimedTransformation
    let loop_anim = synced_loop_animation(Duration::from_millis(1200));
    let track_bg = to_hsla(theme.scrollbar.track);
    let accent = to_hsla(theme.accent);
    let r_min = px(theme.frame.radius_min);

    let synced_bar = |id: &'static str| {
        div()
            .relative()
            .w_full()
            .h(px(sizes.slider_rail))
            .rounded(r_min)
            .bg(track_bg)
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(relative(0.32))
                    .rounded(r_min)
                    .bg(accent)
                    .with_animation(id, loop_anim.clone(), |el, phase| {
                        el.left(relative(-0.32 + phase * 1.32))
                    }),
            )
    };

    let spinner_icon = Icon::new("loader-2")
        .size(px(sizes.icon_lg))
        .color(theme.accent)
        .timed_transformation(TimedTransformation::rotation(
            Duration::from_millis(900),
            Transformation::default(),
        ))
        .theme(theme.clone())
        .density(density);

    let loop_section = Row::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .flex_1()
                .min_w_0()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("synced_loop_animation (1200ms, 60 FPS cap)")
                        .xs()
                        .mono()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(synced_bar("motion-synced-a"))
                .child(synced_bar("motion-synced-b")),
        )
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .gap_medium()
                        .theme(theme.clone())
                        .density(density)
                        .child(spinner_icon)
                        .child(
                            Column::new()
                                .gap_none()
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    Text::new("Icon::timed_transformation")
                                        .xs()
                                        .mono()
                                        .primary()
                                        .theme(theme.clone()),
                                )
                                .child(
                                    Text::new("Scene-level SVG spin")
                                        .xs()
                                        .muted()
                                        .theme(theme.clone()),
                                ),
                        ),
                ),
        );

    // 6. Exit Transitions (`use_presence` & `with_presence_motion`)
    let presence_open = app.state.motion_presence_open;
    let presence = use_presence(
        "story-motion-presence-demo",
        presence_open,
        motion_duration(theme, MotionDuration::Fast),
        window,
        cx,
    );
    let (phase_label, phase_color) = match presence {
        PresencePhase::Hidden => ("Hidden", theme.text.muted),
        PresencePhase::Entering { .. } => ("Entering", theme.status.success),
        PresencePhase::Exiting { .. } => ("Exiting", theme.status.warning),
    };
    let presence_card = Frame::medium()
        .surface(SurfaceKind::Floating)
        .elevation(Elevation::Floating)
        .bordered(true)
        .width(px(220.0))
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Presence Popover")
                .sm()
                .semibold()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new("Enter: Base (ease_out) · Exit: Fast (ease_in)")
                .xs()
                .muted()
                .theme(theme.clone()),
        );
    let presence_snack = Snackbar::new(SnackbarKind::Success, "Presence Snackbar")
        .id("story-presence-snack")
        .theme(theme.clone())
        .density(density);

    let presence_section = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_medium()
                .theme(theme.clone())
                .density(density)
                .child(
                    Badge::new(format!("Phase: {phase_label}"))
                        .color(phase_color)
                        .filled(true)
                        .mono()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new(if presence_open {
                        "Hide (Exit)"
                    } else {
                        "Show (Enter)"
                    })
                    .id("motion-presence-toggle")
                    .compact()
                    .primary()
                    .icon(if presence_open { "eye-off" } else { "sparkles" })
                    .on_click(bind0(cx, |this, _, cx| {
                        this.state.motion_presence_open = !this.state.motion_presence_open;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .density(density)
                .child(with_presence_motion(
                    presence_card,
                    "story-presence-card",
                    presence,
                    theme,
                    MotionDuration::Base,
                    MotionDuration::Fast,
                    SlideDirection::Up,
                ))
                .child(with_presence_motion(
                    presence_snack,
                    "story-presence-toast",
                    presence,
                    theme,
                    MotionDuration::Base,
                    MotionDuration::Fast,
                    SlideDirection::Up,
                )),
        );

    let _ = FrameTier::Small;

    vec![
        component_header_card(StoryId::Motion, app, cx),
        section_card(
            "Reduced Motion & Preference",
            "Live OS detection synced to GPUI App::set_reduce_motion",
            theme,
            density,
            pref_section,
        ),
        section_card(
            "Duration Tokens & Easing Curves",
            "Adjust motion.fast / motion.base / motion.slow in the Theme Inspector and replay",
            theme,
            density,
            easing_section,
        ),
        section_card(
            "Spring Presets (Snappy / Smooth / Gentle)",
            "Near-critically-damped GPUI springs with velocity-preserving mid-flight retargeting",
            theme,
            density,
            spring_rows,
        ),
        section_card(
            "Surface Enter Helper (with_enter_motion)",
            "Opacity fade + 6px relative offset without GPU scale or sibling layout shift",
            theme,
            density,
            enter_section,
        ),
        section_card(
            "Synced Loop & SVG TimedTransformation",
            "Phase-locked ambient progress bars capped at 60 FPS plus scene-level SVG rotation",
            theme,
            density,
            loop_section,
        ),
        section_card(
            "Exit Transitions (use_presence & with_presence_motion)",
            "Keeps overlays mounted during their exit animation; toggle rapidly to test mid-exit reopen",
            theme,
            density,
            presence_section,
        ),
    ]
}
