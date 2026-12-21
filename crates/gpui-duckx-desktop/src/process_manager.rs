//! Bottom-right Floating Island Process Manager widget (`DESIGN.md` §9.2).
//!
//! Purely presentational (`RenderOnce`, zero domain coupling): renders a compact
//! status pill that expands into a scrollable list of active and recently
//! finished background processes with individual stop/dismiss controls.

use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use gpui_duckx_primitives::{
    Badge, Button, Divider, Frame, Icon, ProgressBar, Row, SlideDirection, SurfaceKind, Text,
    motion_duration, resolve_theme, use_presence, with_presence_motion,
};
use gpui_duckx_theme::{Density, Elevation, FrameTier, MotionDuration, Theme, layout};

const PANEL_WIDTH: f32 = 320.0;
const LIST_MAX_HEIGHT: f32 = 260.0;
const PILL_MINI_BAR_WIDTH: f32 = 56.0;

/// Lifecycle state of one [`ProcessItem`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessStatus {
    #[default]
    Running,
    Completed,
    Cancelled,
    Failed,
}

/// View model for one background operation shown in [`ProcessManager`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessItem {
    pub id: SharedString,
    pub icon: SharedString,
    pub title: SharedString,
    pub detail: Option<SharedString>,
    /// `Some(0.0..=1.0)` for determinate progress, `None` for indeterminate activity.
    pub progress: Option<f32>,
    pub status: ProcessStatus,
    pub cancellable: bool,
}

impl ProcessItem {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon: "activity".into(),
            title: title.into(),
            detail: None,
            progress: None,
            status: ProcessStatus::Running,
            cancellable: false,
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn progress(mut self, progress: Option<f32>) -> Self {
        self.progress = progress.map(|p| p.clamp(0.0, 1.0));
        self
    }

    pub fn status(mut self, status: ProcessStatus) -> Self {
        self.status = status;
        self
    }

    pub fn cancellable(mut self, cancellable: bool) -> Self {
        self.cancellable = cancellable;
        self
    }
}

type RcAction = Rc<dyn Fn(&mut Window, &mut App)>;
type RcItemAction = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

/// Bottom-right Floating Island Process Manager showing background tasks.
///
/// Auto-hides (`div()`) when `items` is empty.
#[derive(IntoElement)]
pub struct ProcessManager {
    items: Vec<ProcessItem>,
    expanded: bool,
    phase: f32,
    on_toggle: Option<RcAction>,
    on_cancel: Option<RcItemAction>,
    on_cancel_all: Option<RcAction>,
    on_dismiss: Option<RcItemAction>,
    on_clear_finished: Option<RcAction>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ProcessManager {
    pub fn new(items: impl IntoIterator<Item = ProcessItem>) -> Self {
        Self {
            items: items.into_iter().collect(),
            expanded: false,
            phase: 0.0,
            on_toggle: None,
            on_cancel: None,
            on_cancel_all: None,
            on_dismiss: None,
            on_clear_finished: None,
            theme: None,
            density: None,
        }
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn phase(mut self, phase: f32) -> Self {
        self.phase = phase;
        self
    }

    pub fn on_toggle(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(cb));
        self
    }

    pub fn on_cancel(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(cb));
        self
    }

    pub fn on_cancel_all(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel_all = Some(Rc::new(cb));
        self
    }

    pub fn on_dismiss(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(cb));
        self
    }

    pub fn on_clear_finished(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear_finished = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

impl RenderOnce for ProcessManager {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.items.is_empty() {
            return div().into_any_element();
        }
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let phase = if self.phase.is_finite() {
            self.phase.rem_euclid(1.0)
        } else {
            0.0
        };

        let running_items: Vec<&ProcessItem> = self
            .items
            .iter()
            .filter(|item| item.status == ProcessStatus::Running)
            .collect();
        let running_count = running_items.len();
        let cancellable_running = running_items.iter().filter(|item| item.cancellable).count();
        let failed_count = self
            .items
            .iter()
            .filter(|item| item.status == ProcessStatus::Failed)
            .count();
        let finished_count = self.items.len().saturating_sub(running_count);

        let determinate_sum: f32 = running_items.iter().filter_map(|item| item.progress).sum();
        let determinate_count = running_items
            .iter()
            .filter(|item| item.progress.is_some())
            .count();
        let overall_progress = (determinate_count > 0 && determinate_count == running_count)
            .then(|| (determinate_sum / running_count as f32).clamp(0.0, 1.0));

        let mut container = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(layout::CHROME_GAP))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

        let panel_presence = use_presence(
            "process-manager-panel-presence",
            self.expanded,
            motion_duration(&theme, MotionDuration::Fast),
            window,
            cx,
        );
        if panel_presence.is_visible() {
            let mut header_left = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Processes")
                        .md()
                        .semibold()
                        .primary()
                        .nowrap()
                        .theme(theme.clone()),
                );
            if running_count > 0 {
                header_left = header_left.child(
                    Badge::new(format!("{running_count}"))
                        .mono()
                        .filled(true)
                        .color(theme.accent)
                        .theme(theme.clone())
                        .density(density),
                );
            } else if failed_count > 0 {
                header_left = header_left.child(
                    Badge::new(format!("{failed_count}"))
                        .mono()
                        .filled(true)
                        .color(theme.status.error)
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let mut header_actions = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density);

            if cancellable_running > 1 {
                let mut stop_all = Button::new("Stop all")
                    .id("process-manager-stop-all")
                    .small()
                    .danger(true)
                    .tooltip("Stop all running processes")
                    .theme(theme.clone())
                    .density(density);
                if let Some(cb) = &self.on_cancel_all {
                    let cb = Rc::clone(cb);
                    stop_all = stop_all.on_click(move |window, cx| cb(window, cx));
                }
                header_actions = header_actions.child(stop_all);
            } else if finished_count > 0 {
                let mut clear_btn = Button::new("Clear")
                    .id("process-manager-clear")
                    .small()
                    .ghost()
                    .tooltip("Clear finished processes")
                    .theme(theme.clone())
                    .density(density);
                if let Some(cb) = &self.on_clear_finished {
                    let cb = Rc::clone(cb);
                    clear_btn = clear_btn.on_click(move |window, cx| cb(window, cx));
                }
                header_actions = header_actions.child(clear_btn);
            }

            let mut close_btn = Button::close()
                .id("process-manager-close")
                .small()
                .tooltip("Minimize")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = &self.on_toggle {
                let cb = Rc::clone(cb);
                close_btn = close_btn.on_click(move |window, cx| cb(window, cx));
            }
            header_actions = header_actions.child(close_btn);

            let header = Frame::medium()
                .transparent()
                .row()
                .align_center()
                .justify_between()
                .theme(theme.clone())
                .density(density)
                .child(header_left)
                .child(header_actions);

            let list_scroll_handle = window
                .use_keyed_state(
                    gpui::SharedString::from("process-manager-scroll-handle"),
                    cx,
                    |_, _| gpui::ScrollHandle::new(),
                )
                .read(cx)
                .clone();
            let mut list = div()
                .id("process-manager-list")
                .w_full()
                .max_h(px(LIST_MAX_HEIGHT))
                .overflow_y_scroll()
                .track_scroll(&list_scroll_handle)
                .on_scroll(|_, window, cx| {
                    cx.stop_propagation();
                    window.refresh();
                })
                .flex()
                .flex_col()
                .gap(px(theme.frame.gap(FrameTier::Large)));

            for item in &self.items {
                let status_color = match item.status {
                    ProcessStatus::Running => theme.accent,
                    ProcessStatus::Completed => theme.status.success,
                    ProcessStatus::Cancelled => theme.status.warning,
                    ProcessStatus::Failed => theme.status.error,
                };
                let status_text = match item.status {
                    ProcessStatus::Running => match item.progress {
                        Some(p) => format!("{}%", (p * 100.0).round() as u32),
                        None => "Active".to_string(),
                    },
                    ProcessStatus::Completed => "Done".to_string(),
                    ProcessStatus::Cancelled => "Stopped".to_string(),
                    ProcessStatus::Failed => "Failed".to_string(),
                };

                let left = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Small)))
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(item.icon.clone())
                                .size(px(sizes.icon_small))
                                .color(status_color)
                                .theme(theme.clone()),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Text::new(item.title.clone())
                                .sm()
                                .medium()
                                .primary()
                                .truncate()
                                .theme(theme.clone()),
                        ),
                    );

                let mut right = Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(status_text)
                            .xs()
                            .mono()
                            .color(if item.status == ProcessStatus::Failed {
                                theme.status.error
                            } else {
                                theme.text.muted
                            })
                            .nowrap()
                            .theme(theme.clone()),
                    );

                if item.status == ProcessStatus::Running && item.cancellable {
                    let mut stop = Button::icon_square("player-stop")
                        .id(SharedString::from(format!("proc-stop-{}", item.id)))
                        .small()
                        .danger(true)
                        .tooltip("Stop process")
                        .theme(theme.clone())
                        .density(density);
                    if let Some(cb) = &self.on_cancel {
                        let cb = Rc::clone(cb);
                        let item_id = item.id.clone();
                        stop = stop.on_click(move |window, cx| cb(item_id.clone(), window, cx));
                    }
                    right = right.child(stop);
                } else if item.status != ProcessStatus::Running {
                    let mut dismiss = Button::icon_square("x")
                        .id(SharedString::from(format!("proc-dismiss-{}", item.id)))
                        .small()
                        .ghost()
                        .tooltip("Dismiss")
                        .theme(theme.clone())
                        .density(density);
                    if let Some(cb) = &self.on_dismiss {
                        let cb = Rc::clone(cb);
                        let item_id = item.id.clone();
                        dismiss =
                            dismiss.on_click(move |window, cx| cb(item_id.clone(), window, cx));
                    }
                    right = right.child(dismiss);
                }

                let top_row = Row::new()
                    .gap_small()
                    .align_center(true)
                    .justify_between()
                    .fill()
                    .theme(theme.clone())
                    .density(density)
                    .child(left)
                    .child(right);

                let mut row_frame = Frame::medium()
                    .surface(SurfaceKind::Panel)
                    .bordered(true)
                    .col()
                    .theme(theme.clone())
                    .density(density)
                    .child(top_row);

                if let Some(detail) = &item.detail {
                    row_frame = row_frame.child(
                        Text::new(detail.clone())
                            .xs()
                            .color(if item.status == ProcessStatus::Failed {
                                theme.status.error
                            } else {
                                theme.text.muted
                            })
                            .truncate()
                            .theme(theme.clone()),
                    );
                }

                if item.status == ProcessStatus::Running {
                    let bar = match item.progress {
                        Some(p) => ProgressBar::new(p)
                            .id(SharedString::from(format!("proc-pb-{}", item.id))),
                        None => ProgressBar::indeterminate(phase),
                    }
                    .color(theme.accent)
                    .theme(theme.clone())
                    .density(density);
                    row_frame = row_frame.child(bar);
                }

                list = list.child(row_frame);
            }

            let list_wrap = div()
                .relative()
                .w_full()
                .overflow_hidden()
                .rounded(px(theme.frame.radius(FrameTier::Medium)))
                .child(list)
                .child(
                    gpui_duckx_primitives::ScrollEdgeFade::vertical(&list_scroll_handle)
                        .surface(SurfaceKind::Floating)
                        .theme(theme.clone())
                        .density(density),
                );

            let panel = Frame::floating()
                .width(px(PANEL_WIDTH))
                .col()
                .theme(theme.clone())
                .density(density)
                .child(header)
                .child(Divider::horizontal().theme(theme.clone()))
                .child(list_wrap);

            container = container.child(with_presence_motion(
                panel,
                "process-manager-panel-motion",
                panel_presence,
                &theme,
                MotionDuration::Base,
                MotionDuration::Fast,
                SlideDirection::Up,
            ));
        }

        let (pill_icon, pill_icon_color, pill_label) = if running_count > 0 {
            let label = if running_count == 1 {
                let first = running_items[0];
                if let Some(p) = first.progress {
                    format!("{} · {}%", first.title, (p * 100.0).round() as u32)
                } else {
                    first.title.to_string()
                }
            } else {
                format!("{running_count} processes running")
            };
            ("activity", theme.accent, label)
        } else if failed_count > 0 {
            let label = if failed_count == 1 {
                "1 process failed".to_string()
            } else {
                format!("{failed_count} processes failed")
            };
            ("alert-circle", theme.status.error, label)
        } else {
            let cancelled = self
                .items
                .iter()
                .filter(|item| item.status == ProcessStatus::Cancelled)
                .count();
            let completed = self
                .items
                .iter()
                .filter(|item| item.status == ProcessStatus::Completed)
                .count();
            if completed > 0 {
                (
                    "check",
                    theme.status.success,
                    if completed == 1 && self.items.len() == 1 {
                        format!("{} — Done", self.items[0].title)
                    } else {
                        format!("{completed} completed")
                    },
                )
            } else {
                ("ban", theme.status.warning, format!("{cancelled} stopped"))
            }
        };

        let chevron = if self.expanded {
            "chevron-down"
        } else {
            "chevron-up"
        };

        let mut pill_frame = Frame::medium()
            .surface(SurfaceKind::Floating)
            .bordered(true)
            .elevation(Elevation::Floating)
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .h(px(sizes.button_sm))
                    .pl(px(sizes.inset_x_compact))
                    .flex()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Small)))
                    .child(
                        Icon::new(pill_icon)
                            .size(px(sizes.icon_small))
                            .color(pill_icon_color)
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new(pill_label)
                            .sm()
                            .medium()
                            .primary()
                            .nowrap()
                            .theme(theme.clone()),
                    ),
            );

        if running_count > 0 {
            let bar = match overall_progress {
                Some(p) => ProgressBar::new(p).id("proc-pill-pb"),
                None => ProgressBar::indeterminate(phase),
            }
            .width(px(PILL_MINI_BAR_WIDTH))
            .color(theme.accent)
            .theme(theme.clone())
            .density(density);
            pill_frame =
                pill_frame.child(div().px(px(theme.frame.gap(FrameTier::Small))).child(bar));
        }

        pill_frame = pill_frame.child(
            div()
                .h(px(sizes.button_sm))
                .pr(px(sizes.inset_x_compact))
                .flex()
                .items_center()
                .child(
                    Icon::new(chevron)
                        .size(px(sizes.icon_xs))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                ),
        );

        let mut pill_trigger = div()
            .id("process-manager-pill")
            .cursor_pointer()
            .child(pill_frame);
        if let Some(cb) = &self.on_toggle {
            let cb = Rc::clone(cb);
            pill_trigger = pill_trigger.on_click(move |_, window, cx| cb(window, cx));
        }

        container.child(pill_trigger).into_any_element()
    }
}
