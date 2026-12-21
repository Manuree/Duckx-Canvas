//! App update dialog: release notes (Markdown), progress, and Cancel / Update actions
//! (`DESIGN.md` §9.2). The app owns the check, download, and restart.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, IntoElement, ParentElement, Pixels, RenderOnce, ScrollHandle, SharedString, Styled,
    Window, div, px,
};
use gpui_duckx_primitives::{
    Badge, Button, Frame, Modal, ModalBackdrop, ProgressBar, Scrollbar, SurfaceKind, Text,
    resolve_theme,
};
use gpui_duckx_theme::{Density, FrameTier, TextSize, Theme, UI_FONT_FAMILY};

use crate::canvas_document::{MarkdownStyle, markdown_blocks};

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Where the update is in its lifecycle. Drives the primary button and the status area.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateModalPhase {
    /// Release notes shown; Update starts the download.
    #[default]
    Available,
    /// Downloading the release archive. `progress` is `0.0..=1.0` when the size is known.
    Downloading {
        progress: Option<f32>,
        detail: Option<SharedString>,
    },
    /// Unpacking and replacing the executable.
    Installing,
    /// Installed; the app restarts when the user confirms (or after a save prompt).
    RestartRequired,
    /// The release has no build for this platform or the install folder is read-only.
    /// The primary button opens the release page instead.
    Manual { reason: SharedString },
    /// The last attempt failed. The primary button retries.
    Error(SharedString),
}

impl UpdateModalPhase {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdateModalPhase::Downloading { .. } | UpdateModalPhase::Installing
        )
    }

    fn primary_label(&self) -> &'static str {
        match self {
            UpdateModalPhase::Available => "Update",
            UpdateModalPhase::Downloading { .. } => "Downloading…",
            UpdateModalPhase::Installing => "Installing…",
            UpdateModalPhase::RestartRequired => "Restart Now",
            UpdateModalPhase::Manual { .. } => "Open Release Page",
            UpdateModalPhase::Error(_) => "Retry",
        }
    }
}

/// Modal listing a release's patch notes (rendered as Markdown) with Cancel / Update.
#[derive(IntoElement)]
pub struct UpdateModal {
    current_version: SharedString,
    new_version: SharedString,
    published: Option<SharedString>,
    notes: SharedString,
    phase: UpdateModalPhase,
    anim: f32,
    width: Pixels,
    notes_height: Pixels,
    backdrop: bool,
    on_cancel: Option<ActionCallback>,
    on_update: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl UpdateModal {
    pub fn new(
        current_version: impl Into<SharedString>,
        new_version: impl Into<SharedString>,
        notes: impl Into<SharedString>,
    ) -> Self {
        Self {
            current_version: current_version.into(),
            new_version: new_version.into(),
            published: None,
            notes: notes.into(),
            phase: UpdateModalPhase::Available,
            anim: 0.0,
            width: px(560.0),
            notes_height: px(320.0),
            backdrop: true,
            on_cancel: None,
            on_update: None,
            theme: None,
            density: None,
        }
    }

    /// Publish date label, such as `2026-11-30`.
    pub fn published(mut self, date: impl Into<SharedString>) -> Self {
        self.published = Some(date.into());
        self
    }

    pub fn phase(mut self, phase: UpdateModalPhase) -> Self {
        self.phase = phase;
        self
    }

    /// Normalized `0.0..1.0` animation phase for indeterminate progress bars.
    pub fn anim(mut self, phase: f32) -> Self {
        self.anim = phase.rem_euclid(1.0);
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Maximum height of the scrollable notes area.
    pub fn notes_height(mut self, height: Pixels) -> Self {
        self.notes_height = height;
        self
    }

    pub fn backdrop(mut self, backdrop: bool) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// Cancel button, close button, and backdrop click (ignored while busy).
    pub fn on_cancel(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(cb));
        self
    }

    /// Primary button. Its meaning follows [`UpdateModalPhase`].
    pub fn on_update(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_update = Some(Rc::new(cb));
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

impl RenderOnce for UpdateModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let busy = self.phase.is_busy();
        // Busy: the download thread keeps running, so the dialog cannot be dismissed.
        let on_cancel = if busy { None } else { self.on_cancel.clone() };

        let scroll_handle = window
            .use_keyed_state(
                SharedString::from("update-notes-scroll-handle"),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();

        let versions = Frame::medium()
            .transparent()
            .row()
            .align_center()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                Badge::new(format!("Installed v{}", self.current_version))
                    .color(theme.text.muted)
                    .theme(theme.clone())
                    .density(density),
            )
            .child(Text::new("→").sm().muted().theme(theme.clone()))
            .child(
                Badge::new(self.new_version.clone())
                    .color(theme.accent)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            )
            .when_some(self.published, |row, date| {
                row.child(
                    div().flex_1().min_w_0().flex().justify_end().child(
                        Text::new(format!("Published {date}"))
                            .xs()
                            .muted()
                            .nowrap()
                            .theme(theme.clone()),
                    ),
                )
            });

        let font_size = px(theme.typography.size(TextSize::Md));
        let style = MarkdownStyle {
            font_family: UI_FONT_FAMILY.into(),
            font_size,
            line_height: font_size * 1.5,
            text_color: theme.text.primary,
            muted_color: theme.text.secondary,
            accent_color: theme.accent,
            code_block_bg: theme.field.hover_bg,
        };
        let notes_body = if self.notes.trim().is_empty() {
            vec![
                Text::new("No release notes were published for this version.")
                    .sm()
                    .muted()
                    .theme(theme.clone())
                    .into_any_element(),
            ]
        } else {
            markdown_blocks(self.notes.as_ref(), &style)
        };
        let inner_pad = px(theme.frame.padding(FrameTier::Large));
        let scrollbar_gutter = px(sizes.scrollbar + theme.frame.gap(FrameTier::Medium));
        let notes_content = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .pl(inner_pad)
            .pr(inner_pad + scrollbar_gutter)
            .py(inner_pad)
            .flex()
            .flex_col()
            .children(notes_body);

        let notes_viewport = div()
            .relative()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id("update-notes-scroll")
                    .w_full()
                    .min_w_0()
                    .max_h(self.notes_height)
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(notes_content),
            )
            .child(
                Scrollbar::vertical("update-notes-scrollbar", &scroll_handle)
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                gpui_duckx_primitives::ScrollEdgeFade::vertical(&scroll_handle)
                    .surface(SurfaceKind::Field)
                    .theme(theme.clone())
                    .density(density),
            );

        let notes = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .overflow_hidden()
            .fill_width()
            .min_w_0()
            .theme(theme.clone())
            .density(density)
            .child(notes_viewport);

        let status: Option<gpui::AnyElement> = match &self.phase {
            UpdateModalPhase::Available => None,
            UpdateModalPhase::Downloading { progress, detail } => {
                let mut bar = match progress {
                    Some(p) => ProgressBar::new(*p).label("Downloading update"),
                    None => ProgressBar::indeterminate(self.anim).label("Downloading update"),
                };
                if let Some(detail) = detail {
                    bar = bar.label(format!("Downloading update · {detail}"));
                }
                Some(bar.theme(theme.clone()).density(density).into_any_element())
            }
            UpdateModalPhase::Installing => Some(
                ProgressBar::indeterminate(self.anim)
                    .label("Installing…")
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
            ),
            UpdateModalPhase::RestartRequired => Some(
                Text::new("Update installed. Restart Duckx Canvas to finish.")
                    .sm()
                    .color(theme.status.success)
                    .theme(theme.clone())
                    .into_any_element(),
            ),
            UpdateModalPhase::Manual { reason } => Some(
                Text::new(reason.clone())
                    .sm()
                    .color(theme.status.warning)
                    .theme(theme.clone())
                    .into_any_element(),
            ),
            UpdateModalPhase::Error(message) => Some(
                Text::new(message.clone())
                    .sm()
                    .color(theme.status.error)
                    .theme(theme.clone())
                    .into_any_element(),
            ),
        };

        let mut cancel_btn =
            Button::new(if matches!(self.phase, UpdateModalPhase::RestartRequired) {
                "Later"
            } else {
                "Cancel"
            })
            .id("update-cancel")
            .disabled(busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_cancel.clone() {
            cancel_btn = cancel_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut update_btn = Button::new(self.phase.primary_label())
            .id("update-confirm")
            .icon(match self.phase {
                UpdateModalPhase::RestartRequired => "refresh",
                UpdateModalPhase::Manual { .. } => "external-link",
                _ => "download",
            })
            .primary()
            .disabled(busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_update
            && !busy
        {
            update_btn = update_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut modal = Modal::new(format!("Update to {}", self.new_version))
            .id("update-modal")
            .icon("download")
            .subtitle("Release notes")
            .width(self.width)
            .theme(theme.clone())
            .density(density)
            .child(versions)
            .child(notes)
            .action(cancel_btn)
            .action(update_btn);
        if let Some(status) = status {
            modal = modal.child(
                Frame::medium()
                    .transparent()
                    .col()
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(status),
            );
        }
        if let Some(cb) = on_cancel.clone() {
            modal = modal.on_close(move |w, cx| cb(w, cx));
        }

        if !self.backdrop {
            return modal.into_any_element();
        }
        ModalBackdrop::new("update-modal-backdrop")
            .on_dismiss_rc(on_cancel)
            .theme(theme)
            .child(modal)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_labels_and_busy() {
        assert_eq!(UpdateModalPhase::Available.primary_label(), "Update");
        assert!(UpdateModalPhase::Installing.is_busy());
        assert!(
            UpdateModalPhase::Downloading {
                progress: Some(0.5),
                detail: None
            }
            .is_busy()
        );
        assert!(!UpdateModalPhase::Error("x".into()).is_busy());
        assert_eq!(
            UpdateModalPhase::RestartRequired.primary_label(),
            "Restart Now"
        );
    }
}
