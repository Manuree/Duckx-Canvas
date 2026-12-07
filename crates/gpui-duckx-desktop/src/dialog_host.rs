//! Routes GPUI's `window.prompt(...)` through the in-app [`Dialog`] on every OS
//! (`DESIGN.md` §9.2). Install once with [`install_dialog_prompts`].
//!
//! [`DuckxPromptView`] is the one Entity view in the kit: GPUI's prompt hook
//! (`App::set_prompt_builder`) requires a `Render + Focusable + EventEmitter<PromptResponse>`
//! view. It only adapts the prompt arguments and renders the stateless `Dialog`.

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, PromptButton, PromptLevel,
    PromptResponse, Render, SharedString, Window, div,
};
use gpui_duckx_primitives::{Dialog, DialogButton, DialogLevel, resolve_default_button};

/// Maps a GPUI prompt level to a dialog level.
pub fn dialog_level_for_prompt(level: PromptLevel) -> DialogLevel {
    match level {
        PromptLevel::Info => DialogLevel::Info,
        PromptLevel::Warning => DialogLevel::Warning,
        PromptLevel::Critical => DialogLevel::Critical,
    }
}

/// Maps GPUI prompt buttons to dialog buttons, keeping their indices.
/// `Ok` → Primary, `Cancel` → Cancel, `Other` → Secondary, except that the first
/// `Other` becomes Primary when the prompt has no `Ok` button ("Save" in
/// Save / Don't Save / Cancel).
pub fn dialog_buttons_for_prompt(answers: &[PromptButton]) -> Vec<DialogButton> {
    let has_ok = answers.iter().any(|a| matches!(a, PromptButton::Ok(_)));
    let first_other = answers
        .iter()
        .position(|a| matches!(a, PromptButton::Other(_)));
    answers
        .iter()
        .enumerate()
        .map(|(ix, answer)| match answer {
            PromptButton::Ok(label) => DialogButton::primary(label.clone()),
            PromptButton::Cancel(label) => DialogButton::cancel(label.clone()),
            PromptButton::Other(label) if !has_ok && Some(ix) == first_other => {
                DialogButton::primary(label.clone())
            }
            PromptButton::Other(label) => DialogButton::secondary(label.clone()),
        })
        .collect()
}

/// GPUI prompt view that renders a [`Dialog`] and emits [`PromptResponse`].
pub struct DuckxPromptView {
    title: SharedString,
    message: Option<SharedString>,
    level: DialogLevel,
    buttons: Vec<DialogButton>,
    focused: Option<usize>,
    focus: FocusHandle,
}

impl DuckxPromptView {
    pub fn new(
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
        cx: &mut Context<Self>,
    ) -> Self {
        let buttons = dialog_buttons_for_prompt(answers);
        let focused = resolve_default_button(&buttons, None);
        Self {
            title: SharedString::from(message.to_string()),
            message: detail.map(|d| SharedString::from(d.to_string())),
            level: dialog_level_for_prompt(level),
            buttons,
            focused,
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PromptResponse> for DuckxPromptView {}

impl Focusable for DuckxPromptView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DuckxPromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Focus trap: anything that grabbed focus while the prompt is up gives it back.
        if !self.focus.is_focused(window) {
            self.focus.focus(window, cx);
        }
        let view = cx.entity();
        let focus_view = view.clone();
        let mut dialog = Dialog::new("duckx-prompt", self.title.clone())
            .level(self.level)
            .buttons(self.buttons.iter().cloned())
            .focused(self.focused)
            .focus_handle(self.focus.clone())
            .on_choose(move |ix, _, cx| {
                view.update(cx, |_, cx| cx.emit(PromptResponse(ix)));
            })
            .on_focus_change(move |ix, _, cx| {
                focus_view.update(cx, |this, cx| {
                    this.focused = Some(ix);
                    cx.notify();
                });
            });
        if let Some(message) = &self.message {
            dialog = dialog.message(message.clone());
        }
        div().relative().size_full().child(dialog)
    }
}

/// Replaces native / fallback prompts with the in-app [`Dialog`] for every window.
pub fn install_dialog_prompts(cx: &mut App) {
    cx.set_prompt_builder(|level, message, detail, answers, handle, window, cx| {
        let view = cx.new(|cx| DuckxPromptView::new(level, message, detail, answers, cx));
        handle.with_view(view, window, cx)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_duckx_primitives::DialogButtonRole;

    fn roles(buttons: &[DialogButton]) -> Vec<DialogButtonRole> {
        buttons.iter().map(|b| b.role).collect()
    }

    #[test]
    fn save_dont_save_cancel() {
        let answers: Vec<PromptButton> = ["Save", "Don't Save", "Cancel"]
            .into_iter()
            .map(PromptButton::from)
            .collect();
        let buttons = dialog_buttons_for_prompt(&answers);
        assert_eq!(
            roles(&buttons),
            vec![
                DialogButtonRole::Primary,
                DialogButtonRole::Secondary,
                DialogButtonRole::Cancel
            ]
        );
        assert_eq!(buttons[1].label.as_ref(), "Don't Save");
    }

    #[test]
    fn ok_stays_primary_and_others_secondary() {
        let answers = vec![
            PromptButton::new("Retry"),
            PromptButton::ok("Ok"),
            PromptButton::cancel("Cancel"),
        ];
        assert_eq!(
            roles(&dialog_buttons_for_prompt(&answers)),
            vec![
                DialogButtonRole::Secondary,
                DialogButtonRole::Primary,
                DialogButtonRole::Cancel
            ]
        );
    }

    #[test]
    fn levels_map() {
        assert_eq!(
            dialog_level_for_prompt(PromptLevel::Info),
            DialogLevel::Info
        );
        assert_eq!(
            dialog_level_for_prompt(PromptLevel::Warning),
            DialogLevel::Warning
        );
        assert_eq!(
            dialog_level_for_prompt(PromptLevel::Critical),
            DialogLevel::Critical
        );
    }

    struct Root;

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    /// Opens a Save / Don't Save / Cancel prompt through the installed builder,
    /// types `keys`, and returns the answer (None while the prompt is still open).
    fn answer_with_keys(cx: &mut gpui::TestAppContext, keys: &str) -> Option<usize> {
        cx.update(install_dialog_prompts);
        let (_root, cx) = cx.add_window_view(|_, _| Root);
        let mut rx = cx.update(|window, cx| {
            window.prompt(
                PromptLevel::Warning,
                "Save changes?",
                Some("Your changes will be lost if you don't save them."),
                &["Save", "Don't Save", "Cancel"],
                cx,
            )
        });
        // Paint once so the prompt view is mounted and focused.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for key in keys.split(' ').filter(|k| !k.is_empty()) {
            cx.simulate_keystrokes(key);
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        cx.run_until_parked();
        rx.try_recv().ok().flatten()
    }

    #[gpui::test]
    fn enter_chooses_default(cx: &mut gpui::TestAppContext) {
        assert_eq!(answer_with_keys(cx, "enter"), Some(0));
    }

    #[gpui::test]
    fn escape_chooses_cancel(cx: &mut gpui::TestAppContext) {
        assert_eq!(answer_with_keys(cx, "escape"), Some(2));
    }

    #[gpui::test]
    fn tab_moves_focus_before_enter(cx: &mut gpui::TestAppContext) {
        // Prompt footer (no destructive role): Cancel, Don't Save, Save →
        // focus order [2, 1, 0]; Tab from Save wraps to Cancel.
        assert_eq!(answer_with_keys(cx, "tab enter"), Some(2));
    }

    #[gpui::test]
    fn shift_tab_moves_focus_backwards(cx: &mut gpui::TestAppContext) {
        assert_eq!(answer_with_keys(cx, "shift-tab enter"), Some(1));
    }

    #[gpui::test]
    fn other_keys_do_not_answer(cx: &mut gpui::TestAppContext) {
        assert_eq!(answer_with_keys(cx, "s d"), None);
    }
}
