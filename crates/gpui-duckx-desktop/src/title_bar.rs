//! Custom desktop window title bar (DESIGN.md §2, §9.2).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, IntoElement, MouseButton, MouseDownEvent, ParentElement, RenderOnce,
    SharedString, Styled, Window, WindowControlArea, canvas, div, px,
};
use gpui_duckx_primitives::{Button, Divider, Frame, Icon, Row, Text, resolve_theme, to_hsla};
use gpui_duckx_theme::{Density, FrameTier, Theme, layout};

pub type WindowCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub type TitlePillLeftCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;

struct TitleBarDragState {
    should_move: bool,
}

fn wrap_occluded_slot(el: impl IntoElement, enabled: bool) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .when(enabled, |d| d.occlude())
        .child(el)
}

fn attach_window_control(
    d: gpui::Stateful<gpui::Div>,
    enabled: bool,
    is_windows: bool,
    area: WindowControlArea,
    callback: Option<WindowCallback>,
) -> gpui::Stateful<gpui::Div> {
    if !enabled {
        return d;
    }
    let d = d.occlude();
    if is_windows && callback.is_none() {
        d.window_control_area(area)
    } else {
        d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
            cx.stop_propagation();
            if let Some(ref cb) = callback {
                cb(w, cx);
            } else {
                match area {
                    WindowControlArea::Min => w.minimize_window(),
                    WindowControlArea::Max => w.zoom_window(),
                    WindowControlArea::Close => w.remove_window(),
                    WindowControlArea::Drag => {}
                }
            }
        })
    }
}

/// Floating-chrome window title bar (`28px` row + `2 × 10px chrome.gap` on Desktop).
#[derive(IntoElement)]
pub struct WindowTitleBar {
    title: SharedString,
    subtitle: Option<SharedString>,
    dirty: bool,
    left_slot: Option<AnyElement>,
    center_slot: Option<AnyElement>,
    right_slot: Option<AnyElement>,
    /// Shown just left of the minimize button, in both the full bar and the drag strip.
    controls_leading: Option<AnyElement>,
    interactive_window_controls: bool,
    /// Transparent strip used only to drag the window. Window controls stay on the right.
    drag_only: bool,
    on_minimize: Option<WindowCallback>,
    on_maximize: Option<WindowCallback>,
    on_close: Option<WindowCallback>,
    on_title_pill_left: Option<TitlePillLeftCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl WindowTitleBar {
    /// Empty drag strip with window controls and no title or slots.
    pub fn drag_zone() -> Self {
        Self::new("").drag_only(true)
    }

    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            dirty: false,
            left_slot: None,
            center_slot: None,
            right_slot: None,
            controls_leading: None,
            interactive_window_controls: true,
            drag_only: false,
            on_minimize: None,
            on_maximize: None,
            on_close: None,
            on_title_pill_left: None,
            theme: None,
            density: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    pub fn left_slot(mut self, el: impl IntoElement) -> Self {
        self.left_slot = Some(el.into_any_element());
        self
    }

    pub fn center_slot(mut self, el: impl IntoElement) -> Self {
        self.center_slot = Some(el.into_any_element());
        self
    }

    pub fn right_slot(mut self, el: impl IntoElement) -> Self {
        self.right_slot = Some(el.into_any_element());
        self
    }

    /// Places `el` immediately left of the window controls (minimize / maximize / close).
    /// Unlike [`right_slot`](Self::right_slot), it also shows on the [`drag_zone`](Self::drag_zone)
    /// strip. Used for the app's Update button.
    pub fn controls_leading(mut self, el: impl IntoElement) -> Self {
        self.controls_leading = Some(el.into_any_element());
        self
    }

    pub fn interactive_window_controls(mut self, enabled: bool) -> Self {
        self.interactive_window_controls = enabled;
        self
    }

    /// Drops the title, brand, and slots. The bar is a transparent drag region.
    pub fn drag_only(mut self, enabled: bool) -> Self {
        self.drag_only = enabled;
        self
    }

    pub fn on_minimize(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_minimize = Some(Rc::new(cb));
        self
    }

    pub fn on_maximize(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_maximize = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    /// Reports the centered title pill's painted left X edge in window pixels (in `drag_only` mode).
    pub fn on_title_pill_left(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_title_pill_left = Some(Rc::new(cb));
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

impl RenderOnce for WindowTitleBar {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let height = match density {
            Density::Desktop => layout::title_bar_height(),
            Density::Touch => sizes.bar + layout::CHROME_GAP * 2.0,
        };
        let btn_side = layout::title_bar_button_size(density);
        let hover_bg = to_hsla(theme.titlebar_button_hover_bg);
        let close_hover = to_hsla(theme.button.danger_hover_bg);
        let close_active = to_hsla(theme.button.danger_active_bg);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let is_max = window.is_maximized();
        let is_windows = cfg!(target_os = "windows");
        let win_controls_enabled = self.interactive_window_controls;
        let drag_only = self.drag_only;
        let document_title = self.title.clone();
        let mut leading_slot = self.left_slot.take();
        let controls_leading = self.controls_leading.take();

        let brand = (!drag_only).then(|| {
            Row::new()
                .gap_medium()
                .theme(theme.clone())
                .child(
                    div()
                        .w(px(sizes.chip))
                        .h(px(sizes.chip))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(small_r)
                        .bg(to_hsla(theme.accent.opacity(0.16)))
                        .child(
                            Icon::new("layout-grid")
                                .size(px(sizes.icon_small))
                                .color(theme.accent)
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    Text::new(self.title)
                        .md()
                        .semibold()
                        .primary()
                        .nowrap()
                        .theme(theme.clone()),
                )
                .when(self.dirty, |r| {
                    r.child(
                        div()
                            .w(px(sizes.slider_rail))
                            .h(px(sizes.slider_rail))
                            .rounded_full()
                            .bg(to_hsla(theme.accent)),
                    )
                })
                .when_some(self.subtitle, |r, sub| {
                    r.child(Text::new(sub).sm().muted().nowrap().theme(theme.clone()))
                })
        });

        let left_group = brand.map(|brand| {
            Row::new()
                .gap_large()
                .theme(theme.clone())
                .child(brand)
                .when_some(leading_slot.take(), |r, slot| {
                    r.child(wrap_occluded_slot(slot, win_controls_enabled))
                })
        });

        let win_button_specs = [
            (
                "tb-min",
                "minus",
                hover_bg,
                WindowControlArea::Min,
                self.on_minimize,
            ),
            (
                "tb-max",
                if is_max { "minimize" } else { "maximize" },
                hover_bg,
                WindowControlArea::Max,
                self.on_maximize,
            ),
            (
                "tb-close",
                "x",
                close_hover,
                WindowControlArea::Close,
                self.on_close,
            ),
        ];

        let win_buttons =
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .children(
                    win_button_specs
                        .into_iter()
                        .map(|(id, icon, hover, area, cb)| {
                            let is_close = area == WindowControlArea::Close;
                            let mut ic = Icon::new(icon)
                                .fill_height()
                                .color(theme.text.secondary)
                                .theme(theme.clone());
                            if is_close {
                                ic = ic
                                    .group_hover_color("tb-close-grp", theme.button.danger_hover_fg)
                                    .group_active_color(
                                        "tb-close-ic",
                                        "tb-close-grp",
                                        theme.button.danger_active_fg,
                                    );
                            }
                            let btn = div()
                                .id(id)
                                .w(px(btn_side))
                                .h(px(btn_side))
                                .p(px(sizes.inset_icon_medium))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(small_r)
                                .cursor_pointer()
                                .when(is_close, |d| {
                                    d.group("tb-close-grp").active(move |s| s.bg(close_active))
                                })
                                .hover(move |s| s.bg(hover))
                                .child(ic);
                            attach_window_control(btn, win_controls_enabled, is_windows, area, cb)
                        }),
                );

        let mut bar = if drag_only {
            let title_pill = (!document_title.is_empty()).then(|| {
                let mut content = div()
                    .h_full()
                    .px(px(sizes.inset_x_compact))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Small)))
                    .child(
                        Text::new(document_title)
                            .xs()
                            .medium()
                            .color(theme.button.idle_fg)
                            .nowrap()
                            .theme(theme.clone()),
                    );
                if self.dirty {
                    content = content.child(
                        Text::new("●")
                            .sm()
                            .mono()
                            .muted()
                            .nowrap()
                            .theme(theme.clone()),
                    );
                }
                let mut name = Frame::small()
                    .row()
                    .align_center()
                    .height(px(sizes.button_sm))
                    .max_width(px(layout::TITLE_PILL_MAX_WIDTH))
                    .fill(theme.button_bg())
                    .border_color(theme.button.border_idle)
                    .theme(theme.clone())
                    .density(density)
                    .child(content);
                if let Some(shadows) = Button::chrome_shadow(&theme) {
                    name = name.shadows(shadows);
                }
                name
            });

            div()
                .id("window-title-bar")
                .relative()
                .w_full()
                .h(px(height))
                .pt(px(layout::CHROME_GAP))
                .pr(px(layout::CHROME_GAP))
                .pb(px(layout::CHROME_GAP))
                .pl(px(layout::CHROME_GAP))
                .flex()
                .flex_row()
                .items_center()
                .bg(to_hsla(theme.canvas.bg.opacity(0.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .when_some(leading_slot.take(), |d, slot| {
                            d.child(wrap_occluded_slot(slot, win_controls_enabled))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(theme.frame.gap(FrameTier::Medium)))
                        .when_some(controls_leading, |d, el| {
                            d.child(wrap_occluded_slot(el, win_controls_enabled))
                        })
                        .child(wrap_occluded_slot(win_buttons, win_controls_enabled)),
                )
                .when_some(title_pill, |d, pill| {
                    let pill_el = if let Some(cb) = self.on_title_pill_left {
                        div()
                            .relative()
                            .child(pill)
                            .child(
                                canvas(
                                    move |bounds, window, cx| {
                                        cb(bounds.origin.x.as_f32(), window, cx);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .into_any_element()
                    } else {
                        pill.into_any_element()
                    };
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pill_el),
                    )
                })
        } else {
            let right_group = Row::new()
                .gap_large()
                .theme(theme.clone())
                .when_some(self.right_slot, |r, slot| {
                    r.child(wrap_occluded_slot(slot, win_controls_enabled))
                })
                .child(
                    Divider::vertical()
                        .length(px(sizes.icon))
                        .theme(theme.clone()),
                )
                .when_some(controls_leading, |r, el| {
                    r.child(wrap_occluded_slot(el, win_controls_enabled))
                })
                .child(wrap_occluded_slot(win_buttons, win_controls_enabled));

            let mut bar = div()
                .id("window-title-bar")
                .w_full()
                .h(px(height))
                .px(px(layout::CHROME_GAP))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(to_hsla(theme.panel_surface()))
                .border_b_1()
                .border_color(to_hsla(theme.panel_border()));
            if let Some(left_group) = left_group {
                bar = bar.child(left_group);
            }
            if let Some(center) = self.center_slot {
                bar = bar.child(wrap_occluded_slot(center, win_controls_enabled));
            }
            bar.child(right_group)
        };

        if win_controls_enabled {
            // Block hits behind the strip. On Windows a caption click is still
            // delivered as a mouse-down, and `stop_propagation` from a node card
            // under the bar cancels the window drag.
            bar = bar.occlude().window_control_area(WindowControlArea::Drag);

            if !is_windows {
                let drag_state =
                    window.use_state(cx, |_, _| TitleBarDragState { should_move: false });
                bar = bar
                    .on_mouse_down_out(window.listener_for(&drag_state, |state, _, _, _| {
                        state.should_move = false;
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        window.listener_for(&drag_state, |state, ev: &MouseDownEvent, w, _| {
                            if ev.click_count >= 2 {
                                state.should_move = false;
                                if cfg!(target_os = "macos") {
                                    w.titlebar_double_click();
                                } else {
                                    w.zoom_window();
                                }
                            } else {
                                state.should_move = true;
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        window.listener_for(&drag_state, |state, _, _, _| {
                            state.should_move = false;
                        }),
                    )
                    .on_mouse_move(window.listener_for(&drag_state, |state, _, w, _| {
                        if state.should_move {
                            state.should_move = false;
                            w.start_window_move();
                        }
                    }));

                if cfg!(target_os = "linux") {
                    bar = bar.on_mouse_down(MouseButton::Right, |ev, w, _| {
                        w.show_window_menu(ev.position);
                    });
                }
            }
        }

        bar
    }
}
