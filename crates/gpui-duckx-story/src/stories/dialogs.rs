//! `Dialog` story: every `DialogLevel`, 1–3 button layouts with the focus ring, a live
//! keyboard-trapped dialog, and GPUI `window.prompt` routed through
//! `install_dialog_prompts` (`DuckxPromptView`).

use gpui::{AnyElement, Context, ParentElement, PromptLevel, Styled, div, px};
use gpui_duckx::{
    Button, Column, Dialog, DialogButton, DialogLevel, Frame, Row, Text, chrome_layout,
};

use crate::state::StoryId;
use crate::stories::{bind, bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

fn sample_buttons(count: usize) -> Vec<DialogButton> {
    match count {
        1 => vec![DialogButton::primary("OK")],
        2 => vec![DialogButton::primary("Yes"), DialogButton::cancel("No")],
        _ => vec![
            DialogButton::primary("Save"),
            DialogButton::destructive("Don't Save"),
            DialogButton::cancel("Cancel"),
        ],
    }
}

fn sample_copy(level: DialogLevel) -> (&'static str, &'static str) {
    match level {
        DialogLevel::Info => (
            "Recover unsaved changes for \"Moodboard\"?",
            "Duckx Canvas found an autosaved recovery copy from a previous session.",
        ),
        DialogLevel::Question => ("Add to Frame 1?", ""),
        DialogLevel::Warning => (
            "Save changes to Moodboard.duckx?",
            "Your changes will be lost if you don't save them.",
        ),
        DialogLevel::Critical => (
            "บันทึกไฟล์ไม่สำเร็จ",
            "The folder is read-only. Choose another location and try again.",
        ),
    }
}

pub fn render(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    // Static previews: each level with 1, 2, and 3 buttons. The default button
    // shows the focus ring because there is no focus handle to check.
    let mut previews = Row::new()
        .fill()
        .wrap()
        .align_center(false)
        .gap_large()
        .theme(theme.clone());
    for (ix, level) in DialogLevel::ALL.into_iter().enumerate() {
        let (title, message) = sample_copy(level);
        let count = [3, 2, 1, 3][ix];
        previews = previews.child(
            Dialog::new(format!("story-dialog-{}", level.label()), title)
                .level(level)
                .message(message)
                .buttons(sample_buttons(count))
                .backdrop(false)
                .theme(theme.clone())
                .density(density),
        );
    }

    let mut launchers = Row::new().wrap().gap_small().theme(theme.clone());
    for (level, count) in [
        (DialogLevel::Warning, 3),
        (DialogLevel::Question, 2),
        (DialogLevel::Info, 1),
    ] {
        launchers = launchers.child(
            Button::new(format!("Open {} ({count})", level.label()))
                .id(format!("story-dialog-open-{}-{count}", level.label()))
                .compact()
                .on_click(bind0(cx, move |this, window, cx| {
                    this.state.dialog_demo = Some((level, count));
                    this.state.dialog_focused = None;
                    this.state.dialog_focus.focus(window, cx);
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }
    launchers = launchers.child(
        Button::new("window.prompt → DuckxPromptView")
            .id("story-dialog-gpui-prompt")
            .compact()
            .icon("app-window")
            .on_click(bind0(cx, |_this, window, cx| {
                let rx = window.prompt(
                    PromptLevel::Warning,
                    "Save changes to Moodboard.duckx?",
                    Some("Routed through gpui_duckx::install_dialog_prompts."),
                    &["Save", "Don't Save", "Cancel"],
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    let answer = rx.await.ok();
                    let _ = this.update(cx, |this, cx| {
                        this.state.dialog_last_answer =
                            Some(format!("window.prompt answered {answer:?}"));
                        cx.notify();
                    });
                })
                .detach();
            }))
            .theme(theme.clone())
            .density(density),
    );

    let status =
        Text::new(app.state.dialog_last_answer.clone().unwrap_or_else(|| {
            "No answer yet. Enter / Space choose, Esc cancels, Tab cycles.".into()
        }))
        .sm()
        .muted()
        .theme(theme.clone());

    // Live dialog inside a fixed stage so its backdrop covers only the demo area.
    let mut stage = div()
        .relative()
        .w_full()
        .h(px(chrome_layout::DIALOG_WIDTH * 0.6))
        .child(
            div()
                .p(px(theme.frame.gap(gpui_duckx::FrameTier::Large)))
                .child(
                    Text::new("Canvas behind the dialog")
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                ),
        );
    if let Some((level, count)) = app.state.dialog_demo {
        let (title, message) = sample_copy(level);
        let buttons = sample_buttons(count);
        let labels: Vec<String> = buttons.iter().map(|b| b.label.to_string()).collect();
        stage = stage.child(
            Dialog::new("story-dialog-live", title)
                .level(level)
                .message(message)
                .buttons(buttons)
                .focused(app.state.dialog_focused)
                .focus_handle(app.state.dialog_focus.clone())
                .dismiss_on_backdrop(true)
                .on_choose(bind(cx, move |this, ix: usize, _, cx| {
                    this.state.dialog_last_answer = Some(format!("Chose #{ix} ({})", labels[ix]));
                    this.state.dialog_demo = None;
                    cx.notify();
                }))
                .on_focus_change(bind(cx, |this, ix: usize, _, cx| {
                    this.state.dialog_focused = Some(ix);
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    let live = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(launchers)
        .child(status)
        .child(
            Frame::medium()
                .bordered(true)
                .overflow_hidden()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(stage),
        );

    vec![
        component_header_card(StoryId::Dialog, app, cx),
        section_card(
            "Levels & Button Roles",
            "Info · Question · Warning · Critical; Destructive pinned left, Primary rightmost, focus ring on the default",
            theme,
            density,
            previews,
        ),
        section_card_controls(
            "Live Dialog & GPUI Prompts",
            "Focus-trapped dialog (Enter / Space / Esc / Tab / arrows) and window.prompt via DuckxPromptView",
            theme,
            density,
            live,
        ),
    ]
}
