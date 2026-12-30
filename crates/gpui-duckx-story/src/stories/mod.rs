//! Story pages for `gpui-duckx-story`.

pub mod buttons;
pub mod controls;
pub mod desktop_extras;
pub mod dialogs;
pub mod islands;
pub mod modals;
pub mod motion;
pub mod typography;
pub mod widget_gallery;

use gpui::{
    AnyElement, App, ClipboardItem, Context, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};
use gpui_duckx::{
    Badge, Button, Density, Divider, Elevation, Frame, Icon, Row, SurfaceKind, Switch, Text, Theme,
};

use crate::state::StoryId;
use crate::story_shell::StoryApp;

/// Binds a zero-argument component callback (`on_click`, `on_close`, etc.) to `StoryApp`.
pub fn bind0(
    cx: &Context<StoryApp>,
    f: impl Fn(&mut StoryApp, &mut Window, &mut Context<StoryApp>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let view = cx.entity();
    move |window, cx| {
        view.update(cx, |this, cx| f(this, window, cx));
    }
}

/// Binds a single-argument component callback (`on_change`, `on_toggle`, `on_select`, etc.) to `StoryApp`.
pub fn bind<T>(
    cx: &Context<StoryApp>,
    f: impl Fn(&mut StoryApp, T, &mut Window, &mut Context<StoryApp>) + 'static,
) -> impl Fn(T, &mut Window, &mut App) + 'static {
    let view = cx.entity();
    move |val, window, cx| {
        view.update(cx, |this, cx| f(this, val, window, cx));
    }
}

/// Copies text to the OS clipboard and stores confirmation state in `StoryState`.
pub fn copy_to_clipboard(app: &mut StoryApp, text: impl Into<String>, cx: &mut Context<StoryApp>) {
    let s = text.into();
    cx.write_to_clipboard(ClipboardItem::new_string(s.clone()));
    app.state.last_copied = Some(SharedString::from(s));
    cx.notify();
}

/// Standard component header showing the Component Name, file location, API summary,
/// quick state toggles (`Disabled`, `Driven`), and one-click copy buttons.
pub fn component_header_card(
    story: StoryId,
    app: &StoryApp,
    cx: &mut Context<StoryApp>,
) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let full_ref = format!("{} ({})", story.label(), story.file_path());
    let is_copied = app
        .state
        .last_copied
        .as_deref()
        .is_some_and(|c| c == story.file_path() || c == full_ref);

    let copy_both_val = full_ref.clone();
    let copy_path_val = story.file_path().to_string();

    let top_row = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .justify_between()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Icon::new(story.icon())
                        .size(px(sizes.icon_lg))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(story.label())
                        .xl()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(story.crate_name())
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(
                    Switch::new("hdr-disabled", app.state.story_disabled)
                        .label("Disabled")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.story_disabled = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Switch::new("hdr-driven", app.state.story_driven)
                        .label("Driven")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.story_driven = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new("Copy Name & Path")
                        .id("hdr-copy-both")
                        .compact()
                        .primary()
                        .icon("copy")
                        .on_click(bind0(cx, move |this, _, cx| {
                            copy_to_clipboard(this, copy_both_val.clone(), cx);
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::new("Copy Path")
                        .id("hdr-copy-path")
                        .compact()
                        .icon("file-code")
                        .on_click(bind0(cx, move |this, _, cx| {
                            copy_to_clipboard(this, copy_path_val.clone(), cx);
                        }))
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let mut path_row = Row::new()
        .fill()
        .justify_between()
        .wrap()
        .theme(theme.clone())
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .child(
                    Icon::new("file-code")
                        .size(px(sizes.icon_small))
                        .color(theme.accent)
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(story.file_path())
                        .md()
                        .mono()
                        .active()
                        .theme(theme.clone()),
                ),
        );

    if is_copied {
        path_row = path_row.child(
            Badge::new("Copied!")
                .icon("check")
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }

    let meta_box = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(path_row)
        .child(
            Text::new(story.api_signature())
                .sm()
                .mono()
                .secondary()
                .theme(theme.clone()),
        )
        .child(
            Text::new(story.subtitle())
                .sm()
                .muted()
                .theme(theme.clone()),
        );

    Frame::large()
        .surface(SurfaceKind::Panel)
        .elevation(Elevation::Dock)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(top_row)
        .child(meta_box)
        .into_any_element()
}

/// Story section card that places `body` directly inside [`Frame::large()`].
///
/// Use when `body` is already a [`Frame::medium()`], a row/column of [`Frame::medium()`] cards,
/// or a [`Frame::large()`] island preview, so Nested Curves hold without double padding.
pub fn section_card(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    theme: &Theme,
    density: Density,
    body: impl IntoElement,
) -> AnyElement {
    let header = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .justify_between()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new(title)
                .lg()
                .semibold()
                .primary()
                .theme(theme.clone()),
        )
        .child(Text::new(subtitle).sm().muted().theme(theme.clone()));

    Frame::large()
        .surface(SurfaceKind::Panel)
        .elevation(Elevation::Dock)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(Divider::horizontal().theme(theme.clone()))
        .child(div().w_full().child(body))
        .into_any_element()
}

/// Story section card that wraps Small-tier `body` controls inside a transparent [`Frame::medium()`].
///
/// Prevents `Large → Small` tier skipping when the section body consists of Small controls.
pub fn section_card_controls(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    theme: &Theme,
    density: Density,
    body: impl IntoElement,
) -> AnyElement {
    section_card(
        title,
        subtitle,
        theme,
        density,
        Frame::medium()
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(div().w_full().child(body)),
    )
}
