//! In-app message dialog (`DESIGN.md` §9.1): title, message, optional body slot, and a
//! row of role-tagged buttons over a [`ModalBackdrop`].
//!
//! The dialog is stateless like every other component. The parent owns the focused
//! button index and the [`FocusHandle`], and receives `on_choose(index)` (an index into
//! the buttons as they were added, not their visual order) and `on_focus_change(index)`.
//! While the handle is focused the dialog traps the keyboard: Enter / Space choose the
//! focused button, Escape chooses the cancel button, Tab / Shift-Tab cycle the buttons,
//! and every other key stops at the dialog so canvas shortcuts never fire behind it.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnimationExt as _, AnyElement, App, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};
use gpui_duckx_theme::{Color, Density, FrameTier, MotionDuration, Theme, layout};

use crate::button::Button;
use crate::icon::Icon;
use crate::motion::{SlideDirection, enter_animation, with_enter_motion};
use crate::panel::{Frame, SurfaceKind};
use crate::text::Text;
use crate::theme_ext::{resolve_theme, to_hsla};
use gpui_duckx_theme::Elevation;

/// Called with the chosen (or newly focused) button index.
pub type DialogIndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// Callback invoked when a [`ModalBackdrop`] scrim is dismissed.
pub type DismissCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Severity / intent shown by the dialog icon and its color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DialogLevel {
    #[default]
    Info,
    Question,
    Warning,
    Critical,
}

impl DialogLevel {
    pub const ALL: [DialogLevel; 4] = [
        DialogLevel::Info,
        DialogLevel::Question,
        DialogLevel::Warning,
        DialogLevel::Critical,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DialogLevel::Info => "Info",
            DialogLevel::Question => "Question",
            DialogLevel::Warning => "Warning",
            DialogLevel::Critical => "Critical",
        }
    }

    /// Tabler icon name.
    pub fn icon_name(self) -> &'static str {
        match self {
            DialogLevel::Info => "info-circle",
            DialogLevel::Question => "help-circle",
            DialogLevel::Warning => "alert-triangle",
            DialogLevel::Critical => "alert-circle",
        }
    }

    pub fn accent(self, theme: &Theme) -> Color {
        match self {
            DialogLevel::Info => theme.status.info,
            DialogLevel::Question => theme.accent,
            DialogLevel::Warning => theme.status.warning,
            DialogLevel::Critical => theme.status.error,
        }
    }
}

/// What a dialog button means. Drives its style, footer position, and the
/// default Enter / Escape targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DialogButtonRole {
    /// Recommended action: accent fill, rightmost, default Enter target.
    Primary,
    /// Neutral alternative.
    #[default]
    Secondary,
    /// Destroys data ("Don't Save", "Delete"): danger style, pinned to the footer start.
    Destructive,
    /// Backs out without side effects: default Escape target.
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogButton {
    pub label: SharedString,
    pub role: DialogButtonRole,
}

impl DialogButton {
    pub fn new(label: impl Into<SharedString>, role: DialogButtonRole) -> Self {
        Self {
            label: label.into(),
            role,
        }
    }

    pub fn primary(label: impl Into<SharedString>) -> Self {
        Self::new(label, DialogButtonRole::Primary)
    }

    pub fn secondary(label: impl Into<SharedString>) -> Self {
        Self::new(label, DialogButtonRole::Secondary)
    }

    pub fn destructive(label: impl Into<SharedString>) -> Self {
        Self::new(label, DialogButtonRole::Destructive)
    }

    pub fn cancel(label: impl Into<SharedString>) -> Self {
        Self::new(label, DialogButtonRole::Cancel)
    }
}

/// Footer placement: `leading` indices sit at the start of the row, `trailing` at the end.
/// Both lists are in visual (left → right) order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogFooterLayout {
    pub leading: Vec<usize>,
    pub trailing: Vec<usize>,
}

impl DialogFooterLayout {
    /// Destructive buttons go to the start; then Cancel, Secondary, and Primary
    /// last (rightmost). Buttons with the same role keep the order they were added in.
    pub fn compute(buttons: &[DialogButton]) -> Self {
        let pick = |role: DialogButtonRole| {
            buttons
                .iter()
                .enumerate()
                .filter(move |(_, b)| b.role == role)
                .map(|(ix, _)| ix)
        };
        let leading = pick(DialogButtonRole::Destructive).collect();
        let trailing = pick(DialogButtonRole::Cancel)
            .chain(pick(DialogButtonRole::Secondary))
            .chain(pick(DialogButtonRole::Primary))
            .collect();
        Self { leading, trailing }
    }

    /// Visual order of every button, used for Tab cycling.
    pub fn focus_order(&self) -> Vec<usize> {
        self.leading
            .iter()
            .chain(self.trailing.iter())
            .copied()
            .collect()
    }
}

/// Enter target: the explicit index if valid, else the first Primary, else the
/// first non-Cancel / non-Destructive button, else the first button.
pub fn resolve_default_button(buttons: &[DialogButton], explicit: Option<usize>) -> Option<usize> {
    if let Some(ix) = explicit.filter(|ix| *ix < buttons.len()) {
        return Some(ix);
    }
    let first = |role: DialogButtonRole| buttons.iter().position(|b| b.role == role);
    first(DialogButtonRole::Primary)
        .or_else(|| first(DialogButtonRole::Secondary))
        .or_else(|| (!buttons.is_empty()).then_some(0))
}

/// Escape target: the explicit index if valid, else the first Cancel button.
/// `None` means Escape does nothing (the dialog must be answered).
pub fn resolve_cancel_button(buttons: &[DialogButton], explicit: Option<usize>) -> Option<usize> {
    if let Some(ix) = explicit.filter(|ix| *ix < buttons.len()) {
        return Some(ix);
    }
    buttons
        .iter()
        .position(|b| b.role == DialogButtonRole::Cancel)
}

/// Next focused button for Tab (`backwards == false`) or Shift-Tab, wrapping around.
pub fn cycle_focus(order: &[usize], current: usize, backwards: bool) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    let pos = order.iter().position(|ix| *ix == current);
    let next = match (pos, backwards) {
        (None, false) => 0,
        (None, true) => order.len() - 1,
        (Some(p), false) => (p + 1) % order.len(),
        (Some(p), true) => (p + order.len() - 1) % order.len(),
    };
    Some(order[next])
}

/// What a key press inside a focused dialog does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKeyAction {
    Choose(usize),
    Focus(usize),
    /// Swallowed so it never reaches the views behind the dialog.
    Ignore,
}

/// Maps a key to a [`DialogKeyAction`]. `focused` is the button with the focus ring.
pub fn dialog_key_action(
    key: &str,
    shift: bool,
    focused: usize,
    order: &[usize],
    cancel: Option<usize>,
) -> DialogKeyAction {
    match key {
        "enter" | "return" | "space" | "numpad_enter" if order.contains(&focused) => {
            DialogKeyAction::Choose(focused)
        }
        "escape" => cancel.map_or(DialogKeyAction::Ignore, DialogKeyAction::Choose),
        "tab" => cycle_focus(order, focused, shift)
            .map_or(DialogKeyAction::Ignore, DialogKeyAction::Focus),
        "left" | "up" => cycle_focus(order, focused, true)
            .map_or(DialogKeyAction::Ignore, DialogKeyAction::Focus),
        "right" | "down" => cycle_focus(order, focused, false)
            .map_or(DialogKeyAction::Ignore, DialogKeyAction::Focus),
        _ => DialogKeyAction::Ignore,
    }
}

/// Full-window scrim that blocks pointer input to the page and centers its child.
/// Shared by [`Dialog`], `UpdateModal`, the document modals, and progress overlays.
#[derive(IntoElement)]
pub struct ModalBackdrop {
    id: ElementId,
    child: Option<AnyElement>,
    on_dismiss: Option<DismissCallback>,
    theme: Option<Theme>,
}

impl ModalBackdrop {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            child: None,
            on_dismiss: None,
            theme: None,
        }
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.child = Some(el.into_any_element());
        self
    }

    /// Left press on the scrim (outside the child). Without it the press is just swallowed.
    pub fn on_dismiss(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(cb));
        self
    }

    /// Same as [`Self::on_dismiss`] for an already shared callback (or `None`).
    pub fn on_dismiss_rc(mut self, cb: Option<DismissCallback>) -> Self {
        self.on_dismiss = cb;
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }
}

impl RenderOnce for ModalBackdrop {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, None);
        let scrim_id = SharedString::from(format!("{}-scrim", self.id));
        let backdrop_color = theme.backdrop();
        let scrim = div().absolute().inset_0().with_animation(
            scrim_id,
            enter_animation(&theme, MotionDuration::Slow),
            move |el, t| el.bg(to_hsla(backdrop_color.opacity(t.clamp(0.0, 1.0)))),
        );
        let mut backdrop = div()
            .id(self.id)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        backdrop = match self.on_dismiss {
            Some(cb) => backdrop.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                cb(window, cx);
            }),
            None => backdrop.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        };
        backdrop.child(scrim).children(self.child)
    }
}

/// Message dialog (`Large` Modal surface, `layout::DIALOG_WIDTH`), see the module docs.
#[derive(IntoElement)]
pub struct Dialog {
    id: SharedString,
    title: SharedString,
    message: Option<SharedString>,
    body: Vec<AnyElement>,
    level: DialogLevel,
    buttons: Vec<DialogButton>,
    default_button: Option<usize>,
    cancel_button: Option<usize>,
    focused: Option<usize>,
    focus_handle: Option<FocusHandle>,
    backdrop: bool,
    dismiss_on_backdrop: bool,
    on_choose: Option<DialogIndexCallback>,
    on_focus_change: Option<DialogIndexCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Dialog {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            message: None,
            body: Vec::new(),
            level: DialogLevel::Info,
            buttons: Vec::new(),
            default_button: None,
            cancel_button: None,
            focused: None,
            focus_handle: None,
            backdrop: true,
            dismiss_on_backdrop: false,
            on_choose: None,
            on_focus_change: None,
            theme: None,
            density: None,
        }
    }

    /// Secondary text under the title (wraps).
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        let message = message.into();
        self.message = (!message.trim().is_empty()).then_some(message);
        self
    }

    /// Extra content under the message, such as Markdown blocks or a checkbox.
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    pub fn level(mut self, level: DialogLevel) -> Self {
        self.level = level;
        self
    }

    pub fn button(mut self, button: DialogButton) -> Self {
        self.buttons.push(button);
        self
    }

    pub fn buttons(mut self, buttons: impl IntoIterator<Item = DialogButton>) -> Self {
        self.buttons.extend(buttons);
        self
    }

    /// Enter target and initial focus. Defaults to [`resolve_default_button`].
    pub fn default_button(mut self, index: usize) -> Self {
        self.default_button = Some(index);
        self
    }

    /// Escape / backdrop target. Defaults to the first Cancel-role button.
    pub fn cancel_button(mut self, index: usize) -> Self {
        self.cancel_button = Some(index);
        self
    }

    /// Button that shows the focus ring (parent-owned). Defaults to the default button.
    pub fn focused(mut self, index: Option<usize>) -> Self {
        self.focused = index;
        self
    }

    /// Keyboard focus target. The dialog tracks it, refocuses it on any press inside
    /// the shell, and handles Enter / Escape / Tab while it is focused.
    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    /// Wrap in a [`ModalBackdrop`] (default `true`).
    pub fn backdrop(mut self, backdrop: bool) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// Choose the cancel button on a press outside the dialog (default `false`,
    /// like OS alerts).
    pub fn dismiss_on_backdrop(mut self, dismiss: bool) -> Self {
        self.dismiss_on_backdrop = dismiss;
        self
    }

    pub fn on_choose(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_choose = Some(Rc::new(cb));
        self
    }

    pub fn on_focus_change(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_focus_change = Some(Rc::new(cb));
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

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let layout_plan = DialogFooterLayout::compute(&self.buttons);
        let order = layout_plan.focus_order();
        let default_ix = resolve_default_button(&self.buttons, self.default_button);
        let cancel_ix = resolve_cancel_button(&self.buttons, self.cancel_button);
        let focused = self
            .focused
            .filter(|ix| order.contains(ix))
            .or(default_ix)
            .unwrap_or(0);
        let show_ring = self
            .focus_handle
            .as_ref()
            .is_none_or(|handle| handle.is_focused(window));

        let make_button = |ix: usize| {
            let spec = &self.buttons[ix];
            let mut btn = Button::new(spec.label.clone())
                .id(SharedString::from(format!("{}-btn-{ix}", self.id)))
                .focused(show_ring && ix == focused)
                .theme(theme.clone())
                .density(density);
            btn = match spec.role {
                DialogButtonRole::Primary => btn.primary(),
                DialogButtonRole::Destructive => btn.danger(true),
                DialogButtonRole::Secondary | DialogButtonRole::Cancel => btn,
            };
            if let Some(cb) = self.on_choose.clone() {
                btn = btn.on_click(move |window, cx| cb(ix, window, cx));
            }
            btn
        };

        let icon = div().flex_shrink_0().child(
            Icon::new(self.level.icon_name())
                .size(px(sizes.icon))
                .color(self.level.accent(&theme))
                .theme(theme.clone()),
        );
        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Medium)))
            .child(
                Text::new(self.title.clone())
                    .lg()
                    .semibold()
                    .primary()
                    .theme(theme.clone()),
            );
        if let Some(message) = self.message.clone() {
            text_col = text_col.child(Text::new(message).sm().secondary().theme(theme.clone()));
        }
        text_col = text_col.children(self.body);

        let header = Frame::medium()
            .transparent()
            .row()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(icon)
            .child(text_col);

        let footer = Frame::medium()
            .transparent()
            .row()
            .align_center()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .children(layout_plan.leading.iter().map(|ix| make_button(*ix)))
            .child(div().flex_1())
            .children(layout_plan.trailing.iter().map(|ix| make_button(*ix)));

        let shell = Frame::large()
            .surface(SurfaceKind::Modal)
            .elevation(Elevation::Modal)
            .width(px(layout::DIALOG_WIDTH))
            .max_w_full()
            .theme(theme.clone())
            .density(density)
            .child(header)
            .child(footer);

        let mut wrapper = div()
            .id(SharedString::from(format!("{}-shell", self.id)))
            .max_w_full()
            // A press inside the shell never reaches the backdrop or the page.
            .on_mouse_down(MouseButton::Left, {
                let handle = self.focus_handle.clone();
                move |_, window, cx| {
                    if let Some(handle) = &handle {
                        handle.focus(window, cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(with_enter_motion(
                shell,
                SharedString::from(format!("{}-enter", self.id)),
                &theme,
                MotionDuration::Slow,
                SlideDirection::Up,
            ));

        if let Some(handle) = &self.focus_handle {
            let on_choose = self.on_choose.clone();
            let on_focus = self.on_focus_change.clone();
            let order = order.clone();
            wrapper =
                wrapper
                    .track_focus(handle)
                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                        cx.stop_propagation();
                        let key = ev.keystroke.key.as_str();
                        let shift = ev.keystroke.modifiers.shift;
                        match dialog_key_action(key, shift, focused, &order, cancel_ix) {
                            DialogKeyAction::Choose(ix) => {
                                if let Some(cb) = &on_choose {
                                    cb(ix, window, cx);
                                }
                            }
                            DialogKeyAction::Focus(ix) => {
                                if let Some(cb) = &on_focus {
                                    cb(ix, window, cx);
                                }
                            }
                            DialogKeyAction::Ignore => {}
                        }
                    });
        }

        if !self.backdrop {
            return wrapper.into_any_element();
        }
        let mut backdrop = ModalBackdrop::new(SharedString::from(format!("{}-backdrop", self.id)))
            .theme(theme)
            .child(wrapper);
        if self.dismiss_on_backdrop
            && let (Some(ix), Some(cb)) = (cancel_ix, self.on_choose.clone())
        {
            backdrop = backdrop.on_dismiss(move |window, cx| cb(ix, window, cx));
        }
        backdrop.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_prompt() -> Vec<DialogButton> {
        vec![
            DialogButton::primary("Save"),
            DialogButton::destructive("Don't Save"),
            DialogButton::cancel("Cancel"),
        ]
    }

    #[test]
    fn footer_puts_destructive_first_and_primary_last() {
        let plan = DialogFooterLayout::compute(&save_prompt());
        assert_eq!(plan.leading, vec![1]);
        assert_eq!(plan.trailing, vec![2, 0]);
        assert_eq!(plan.focus_order(), vec![1, 2, 0]);
    }

    #[test]
    fn footer_keeps_insertion_order_within_a_role() {
        let buttons = vec![
            DialogButton::secondary("A"),
            DialogButton::primary("P"),
            DialogButton::secondary("B"),
            DialogButton::cancel("C"),
        ];
        let plan = DialogFooterLayout::compute(&buttons);
        assert!(plan.leading.is_empty());
        assert_eq!(plan.trailing, vec![3, 0, 2, 1]);
    }

    #[test]
    fn default_and_cancel_resolution() {
        let buttons = save_prompt();
        assert_eq!(resolve_default_button(&buttons, None), Some(0));
        assert_eq!(resolve_cancel_button(&buttons, None), Some(2));
        assert_eq!(resolve_default_button(&buttons, Some(2)), Some(2));
        // Out of range explicit indices fall back to the role rule.
        assert_eq!(resolve_default_button(&buttons, Some(9)), Some(0));
        assert_eq!(resolve_cancel_button(&buttons, Some(9)), Some(2));

        let yes_no = vec![
            DialogButton::secondary("Yes"),
            DialogButton::secondary("No"),
        ];
        assert_eq!(resolve_default_button(&yes_no, None), Some(0));
        assert_eq!(resolve_cancel_button(&yes_no, None), None);
        assert_eq!(resolve_default_button(&[], None), None);

        let only_destructive = vec![DialogButton::destructive("Delete")];
        assert_eq!(resolve_default_button(&only_destructive, None), Some(0));
    }

    #[test]
    fn tab_cycles_and_wraps() {
        let order = [1, 2, 0];
        assert_eq!(cycle_focus(&order, 1, false), Some(2));
        assert_eq!(cycle_focus(&order, 0, false), Some(1));
        assert_eq!(cycle_focus(&order, 1, true), Some(0));
        assert_eq!(cycle_focus(&order, 7, false), Some(1));
        assert_eq!(cycle_focus(&order, 7, true), Some(0));
        assert_eq!(cycle_focus(&[], 0, false), None);
    }

    #[test]
    fn key_mapping() {
        let order = [1, 2, 0];
        let cancel = Some(2);
        assert_eq!(
            dialog_key_action("enter", false, 0, &order, cancel),
            DialogKeyAction::Choose(0)
        );
        assert_eq!(
            dialog_key_action("space", false, 1, &order, cancel),
            DialogKeyAction::Choose(1)
        );
        assert_eq!(
            dialog_key_action("escape", false, 0, &order, cancel),
            DialogKeyAction::Choose(2)
        );
        assert_eq!(
            dialog_key_action("escape", false, 0, &order, None),
            DialogKeyAction::Ignore
        );
        assert_eq!(
            dialog_key_action("tab", false, 0, &order, cancel),
            DialogKeyAction::Focus(1)
        );
        assert_eq!(
            dialog_key_action("tab", true, 1, &order, cancel),
            DialogKeyAction::Focus(0)
        );
        assert_eq!(
            dialog_key_action("right", false, 2, &order, cancel),
            DialogKeyAction::Focus(0)
        );
        assert_eq!(
            dialog_key_action("s", false, 0, &order, cancel),
            DialogKeyAction::Ignore
        );
        // Enter with no buttons does nothing.
        assert_eq!(
            dialog_key_action("enter", false, 0, &[], None),
            DialogKeyAction::Ignore
        );
    }

    #[test]
    fn level_icons_are_tabler_names() {
        for level in DialogLevel::ALL {
            assert!(!level.icon_name().is_empty());
            assert!(!level.label().is_empty());
        }
    }
}
