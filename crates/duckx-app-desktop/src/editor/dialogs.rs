//! In-app message dialogs (`gpui_duckx::Dialog`) that replace OS message prompts on
//! every platform. [`Editor::show_dialog`] queues a [`DialogSpec`] and returns a
//! receiver with the chosen button index, the same shape as `window.prompt`.
//! A dropped request (queue cleared) resolves the receiver with `Canceled`.

use std::collections::VecDeque;

use futures::channel::oneshot;
use gpui::{AnyElement, Context, FocusHandle, IntoElement, SharedString, Window};
use gpui_duckx::{
    Density, Dialog, DialogButton, DialogLevel, SnackbarKind, Theme, resolve_default_button,
};

use super::Editor;

/// What to ask. Button indices in answers follow the order of [`DialogSpec::button`] calls.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DialogSpec {
    pub title: SharedString,
    pub message: Option<SharedString>,
    pub level: DialogLevel,
    pub buttons: Vec<DialogButton>,
    pub default_button: Option<usize>,
    pub cancel_button: Option<usize>,
}

impl DialogSpec {
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            message: None,
            level: DialogLevel::Info,
            buttons: Vec::new(),
            default_button: None,
            cancel_button: None,
        }
    }

    pub(crate) fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub(crate) fn level(mut self, level: DialogLevel) -> Self {
        self.level = level;
        self
    }

    pub(crate) fn button(mut self, button: DialogButton) -> Self {
        self.buttons.push(button);
        self
    }

    pub(crate) fn default_button(mut self, index: usize) -> Self {
        self.default_button = Some(index);
        self
    }

    pub(crate) fn cancel_button(mut self, index: usize) -> Self {
        self.cancel_button = Some(index);
        self
    }
}

struct PendingDialog {
    id: u64,
    spec: DialogSpec,
    focused: Option<usize>,
    tx: oneshot::Sender<usize>,
}

/// FIFO of dialogs. Only the front one is shown; the next appears when it is answered.
#[derive(Default)]
pub(crate) struct DialogQueue {
    pending: VecDeque<PendingDialog>,
    next_id: u64,
    focus: Option<FocusHandle>,
    restore_focus: Option<FocusHandle>,
}

impl DialogQueue {
    pub(crate) fn push(&mut self, spec: DialogSpec) -> oneshot::Receiver<usize> {
        let (tx, rx) = oneshot::channel();
        let focused = resolve_default_button(&spec.buttons, spec.default_button);
        self.next_id = self.next_id.wrapping_add(1);
        self.pending.push_back(PendingDialog {
            id: self.next_id,
            spec,
            focused,
            tx,
        });
        rx
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.pending.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn current_spec(&self) -> Option<&DialogSpec> {
        self.pending.front().map(|d| &d.spec)
    }

    fn current_id(&self) -> Option<u64> {
        self.pending.front().map(|d| d.id)
    }

    pub(crate) fn set_focused(&mut self, index: usize) {
        if let Some(front) = self.pending.front_mut()
            && index < front.spec.buttons.len()
        {
            front.focused = Some(index);
        }
    }

    /// Resolves the front dialog with `index` and shows the next one.
    /// Out-of-range indices are ignored (returns `false`).
    pub(crate) fn answer(&mut self, index: usize) -> bool {
        let Some(front) = self.pending.front() else {
            return false;
        };
        if index >= front.spec.buttons.len() {
            return false;
        }
        if let Some(front) = self.pending.pop_front() {
            let _ = front.tx.send(index);
        }
        true
    }

    /// Drops every request; their receivers resolve with `Canceled`.
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.pending.clear();
    }
}

impl Editor {
    /// Shows a native picker failure as an Error snackbar (pickers stay native).
    pub(crate) fn report_picker_error(&mut self, message: String, cx: &mut Context<Self>) {
        log::warn!("{message}");
        self.show_toast(SnackbarKind::Error, message, cx);
    }

    /// Queues an in-app dialog and returns the chosen button index.
    pub(crate) fn show_dialog(
        &mut self,
        spec: DialogSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<usize> {
        if !self.dialogs.is_open() {
            self.dialogs.restore_focus = window.focused(cx);
            self.menu = None;
        }
        self.dialogs.focus.get_or_insert_with(|| cx.focus_handle());
        let rx = self.dialogs.push(spec);
        cx.notify();
        rx
    }

    fn answer_dialog(
        &mut self,
        id: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A late key repeat or double click must not answer the next dialog in line.
        if self.dialogs.current_id() != Some(id) || !self.dialogs.answer(index) {
            return;
        }
        if !self.dialogs.is_open() {
            match self.dialogs.restore_focus.take() {
                Some(handle) => handle.focus(window, cx),
                None => self.focus.focus(window, cx),
            }
        }
        cx.notify();
    }

    /// Topmost dialog layer for `CanvasWorkspace::dialog`. Keeps keyboard focus on
    /// the dialog while one is open (focus trap).
    pub(crate) fn dialog_overlay(
        &mut self,
        theme: &Theme,
        density: Density,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let front = self.dialogs.pending.front()?;
        let id = front.id;
        let handle = self
            .dialogs
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if !handle.is_focused(window) {
            handle.focus(window, cx);
        }
        let spec = &front.spec;
        let mut dialog = Dialog::new(
            SharedString::from(format!("editor-dialog-{id}")),
            spec.title.clone(),
        )
        .level(spec.level)
        .buttons(spec.buttons.iter().cloned())
        .focused(front.focused)
        .focus_handle(handle)
        .on_choose({
            let view = cx.entity();
            move |ix, window, cx| {
                view.update(cx, |this, cx| this.answer_dialog(id, ix, window, cx));
            }
        })
        .on_focus_change({
            let view = cx.entity();
            move |ix, _, cx| {
                view.update(cx, |this, cx| {
                    if this.dialogs.current_id() == Some(id) {
                        this.dialogs.set_focused(ix);
                        cx.notify();
                    }
                });
            }
        })
        .theme(theme.clone())
        .density(density);
        if let Some(message) = &spec.message {
            dialog = dialog.message(message.clone());
        }
        if let Some(ix) = spec.default_button {
            dialog = dialog.default_button(ix);
        }
        if let Some(ix) = spec.cancel_button {
            dialog = dialog.cancel_button(ix);
        }
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;

    fn save_spec() -> DialogSpec {
        DialogSpec::new("Save changes?")
            .level(DialogLevel::Warning)
            .button(DialogButton::primary("Save"))
            .button(DialogButton::destructive("Don't Save"))
            .button(DialogButton::cancel("Cancel"))
    }

    #[test]
    fn queue_is_fifo_and_answers_by_index() {
        let mut queue = DialogQueue::default();
        let mut first = queue.push(save_spec());
        let mut second = queue.push(DialogSpec::new("Second").button(DialogButton::primary("Ok")));
        assert_eq!(queue.len(), 2);
        assert_eq!(
            queue.current_spec().map(|s| s.title.as_ref()),
            Some("Save changes?")
        );

        assert!(!queue.answer(7), "out of range is ignored");
        assert!(queue.answer(1));
        assert_eq!(first.try_recv().ok().flatten(), Some(1));
        assert_eq!(
            queue.current_spec().map(|s| s.title.as_ref()),
            Some("Second")
        );
        assert_eq!(second.try_recv().ok().flatten(), None, "not answered yet");

        assert!(queue.answer(0));
        assert_eq!(second.try_recv().ok().flatten(), Some(0));
        assert!(!queue.is_open());
        assert!(!queue.answer(0));
    }

    #[test]
    fn default_focus_and_set_focused() {
        let mut queue = DialogQueue::default();
        let _rx = queue.push(save_spec().default_button(2));
        assert_eq!(queue.pending.front().and_then(|d| d.focused), Some(2));
        queue.set_focused(1);
        assert_eq!(queue.pending.front().and_then(|d| d.focused), Some(1));
        queue.set_focused(9);
        assert_eq!(queue.pending.front().and_then(|d| d.focused), Some(1));
    }

    #[test]
    fn cleared_requests_resolve_as_canceled() {
        let mut queue = DialogQueue::default();
        let rx = queue.push(save_spec());
        queue.clear();
        let answer = rx.now_or_never().expect("resolved");
        assert!(answer.is_err());
        // Call sites map a canceled dialog to their cancel answer.
        assert_eq!(answer.unwrap_or(2), 2);
    }
}
