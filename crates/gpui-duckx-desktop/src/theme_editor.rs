//! Theme Manager & Token/Frame Editor (`ROADMAP.md` Phase 1.1).
//!
//! Core-agnostic (`RenderOnce`), built strictly on `Theme` tokens, `Density`,
//! Tabler icons, and the Nested Curves Frame System (`Large -> Medium -> Small`).

use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, MouseButton, ParentElement, Pixels,
    RenderOnce, SharedString, Styled, Window, div, px,
};
use gpui_duckx_primitives::{
    Badge, Button, ColorPicker, Column, Divider, Frame, Icon, Row, Slider, SurfaceKind, SwatchGrid,
    Text, TextInput, resolve_theme, to_hsla,
};
use gpui_duckx_theme::{
    Appearance, Color, Density, Elevation, FrameRuleInputs, FrameTier, Theme, ThemeEntry,
    ThemeSource, ThemeSwatches, TokenValue,
};

pub type ThemeEventCallback = Rc<dyn Fn(ThemeEditorEvent, &mut Window, &mut App)>;

/// Editor sections inside the right-hand token pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeEditorSection {
    #[default]
    Overview,
    Surfaces,
    Controls,
    CanvasNodes,
    Shadows,
    Frame,
}

impl ThemeEditorSection {
    pub const ALL: [ThemeEditorSection; 6] = [
        ThemeEditorSection::Overview,
        ThemeEditorSection::Surfaces,
        ThemeEditorSection::Controls,
        ThemeEditorSection::CanvasNodes,
        ThemeEditorSection::Shadows,
        ThemeEditorSection::Frame,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeEditorSection::Overview => "Overview",
            ThemeEditorSection::Surfaces => "Surfaces",
            ThemeEditorSection::Controls => "Controls",
            ThemeEditorSection::CanvasNodes => "Canvas & Nodes",
            ThemeEditorSection::Shadows => "Shadows",
            ThemeEditorSection::Frame => "Frame",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            ThemeEditorSection::Overview => "palette",
            ThemeEditorSection::Surfaces => "box",
            ThemeEditorSection::Controls => "adjustments-horizontal",
            ThemeEditorSection::CanvasNodes => "plug-connected",
            ThemeEditorSection::Shadows => "shadow",
            ThemeEditorSection::Frame => "frame",
        }
    }
}

/// Summary row displayed in the theme manager list.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeListItem {
    pub id: SharedString,
    pub name: SharedString,
    pub appearance: Appearance,
    pub source: ThemeSource,
    pub swatches: ThemeSwatches,
    pub theme: Theme,
    pub file_name: Option<SharedString>,
}

impl ThemeListItem {
    pub fn from_entry(entry: &ThemeEntry) -> Self {
        Self {
            id: SharedString::from(entry.id.clone()),
            name: SharedString::from(entry.name.clone()),
            appearance: entry.appearance,
            source: entry.source,
            swatches: entry.swatches(),
            theme: entry.theme.clone(),
            file_name: entry.file_name().map(|f| SharedString::from(f.to_string())),
        }
    }
}

/// Status banner message displayed at the bottom of [`ThemeEditor`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeEditorStatus {
    pub is_error: bool,
    pub text: SharedString,
}

impl ThemeEditorStatus {
    pub fn info(text: impl Into<SharedString>) -> Self {
        Self {
            is_error: false,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<SharedString>) -> Self {
        Self {
            is_error: true,
            text: text.into(),
        }
    }
}

/// View-model props passed to [`ThemeEditor`].
#[derive(Clone, Debug)]
pub struct ThemeEditorProps {
    pub themes: Vec<ThemeListItem>,
    pub active_theme_id: Option<SharedString>,
    pub active_is_read_only: bool,
    pub is_dirty: bool,
    pub theme_name_draft: SharedString,
    pub active_section: ThemeEditorSection,
    pub open_color_token: Option<SharedString>,
    pub custom_palette_colors: Vec<Color>,
    pub status_message: Option<ThemeEditorStatus>,
    pub user_themes_dir: Option<SharedString>,
}

impl Default for ThemeEditorProps {
    fn default() -> Self {
        let catalog = gpui_duckx_theme::ThemeCatalog::builtins_only();
        let themes: Vec<ThemeListItem> = catalog
            .entries()
            .iter()
            .map(ThemeListItem::from_entry)
            .collect();
        let active = themes
            .iter()
            .find(|t| t.id.as_ref() == "builtin:duckx-light")
            .or_else(|| themes.first())
            .cloned();
        Self {
            themes,
            active_theme_id: active.as_ref().map(|t| t.id.clone()),
            active_is_read_only: true,
            is_dirty: false,
            theme_name_draft: active
                .map(|t| t.name)
                .unwrap_or_else(|| SharedString::from("Duckx Light")),
            active_section: ThemeEditorSection::Overview,
            open_color_token: None,
            custom_palette_colors: Vec::new(),
            status_message: None,
            user_themes_dir: None,
        }
    }
}

/// Events emitted by [`ThemeEditor`] to its parent view/controller.
#[derive(Clone, Debug, PartialEq)]
pub enum ThemeEditorEvent {
    SelectTheme(SharedString),
    NameDraftChanged(String),
    RenameCommit(String),
    SetAppearance(Appearance),
    SelectSection(ThemeEditorSection),
    SetAccent(Color),
    SetToken {
        path: SharedString,
        value: TokenValue,
    },
    ResetToken(SharedString),
    SetFrameRules(FrameRuleInputs),
    AutoFixFrame,
    ResetFrame,
    ToggleColorPicker(SharedString),
    CloseColorPicker(SharedString),
    AddPaletteColor(Color),
    RemovePaletteColor(Color),
    Save,
    SaveAs,
    LoadFile,
    Reload,
    Duplicate,
    Delete,
    ResetTheme,
    OpenUserFolder,
}

/// Reusable Theme Manager & Live Token/Frame Editor (`DESIGN.md` §3, §6, §9.2).
#[derive(IntoElement)]
pub struct ThemeEditor {
    props: ThemeEditorProps,
    framed: bool,
    available_width: Option<Pixels>,
    body_height: Pixels,
    fill_height: bool,
    name_focus: Option<FocusHandle>,
    on_event: Option<ThemeEventCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

fn resolved_list_width(available_width: Option<Pixels>, density: Density) -> f32 {
    match density {
        Density::Desktop => match available_width {
            None => 196.0,
            Some(w) => (w.as_f32() * 0.34).clamp(144.0, 196.0),
        },
        Density::Touch => match available_width {
            None => 220.0,
            Some(w) => (w.as_f32() * 0.36).clamp(168.0, 224.0),
        },
    }
}

impl ThemeEditor {
    pub fn new(props: ThemeEditorProps) -> Self {
        Self {
            props,
            framed: true,
            available_width: None,
            body_height: px(480.0),
            fill_height: false,
            name_focus: None,
            on_event: None,
            theme: None,
            density: None,
        }
    }

    /// Sets the available container width so the theme list column narrows smoothly
    /// inside compact dialogs while leaving room for the token editor.
    pub fn available_width(mut self, width: Pixels) -> Self {
        self.available_width = Some(width);
        self
    }

    /// Wraps the editor in a [`Frame::large()`] island (default `true`).
    /// Set to `false` when embedding inside another `Frame::large()` such as `Modal`.
    pub fn framed(mut self, framed: bool) -> Self {
        self.framed = framed;
        self
    }

    /// Sets the height of the two-column theme list + token editor body.
    pub fn body_height(mut self, height: Pixels) -> Self {
        self.body_height = height;
        self
    }

    /// Makes the editor flex-fill its parent height (used inside resizable floating modals).
    pub fn fill_height(mut self, fill: bool) -> Self {
        self.fill_height = fill;
        self
    }

    /// Optional external [`FocusHandle`] for the theme name `TextInput`.
    pub fn name_focus(mut self, handle: FocusHandle) -> Self {
        self.name_focus = Some(handle);
        self
    }

    pub fn on_event(
        mut self,
        cb: impl Fn(ThemeEditorEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(cb));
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

fn round_step(value: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return value;
    }
    let rounded = (value / step).round() * step;
    if rounded.abs() < 1e-4 { 0.0 } else { rounded }
}

fn subsection_header(title: &'static str, note: Option<&'static str>, theme: &Theme) -> AnyElement {
    let mut row = Row::new()
        .fill()
        .wrap()
        .justify_between()
        .theme(theme.clone())
        .child(
            Text::new(title)
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        );
    if let Some(note) = note {
        row = row.child(Text::new(note).xs().muted().theme(theme.clone()));
    }
    row.into_any_element()
}

fn color_token_row(
    label: &'static str,
    path: &'static str,
    color: Color,
    props: &ThemeEditorProps,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let path_shared: SharedString = path.into();
    let is_open = props
        .open_color_token
        .as_ref()
        .is_some_and(|open| open == &path_shared);
    let picker_id: ElementId = SharedString::from(format!("te-cp-{path}")).into();

    let mut picker = ColorPicker::new(picker_id, color)
        .compact()
        .show_hex(true)
        .open(is_open)
        .custom_colors(props.custom_palette_colors.clone())
        .theme(theme.clone())
        .density(density);

    if let Some(cb) = on_event.clone() {
        let p_toggle = path_shared.clone();
        let cb_toggle = cb.clone();
        picker = picker.on_toggle_open(move |w, cx| {
            cb_toggle(ThemeEditorEvent::ToggleColorPicker(p_toggle.clone()), w, cx);
        });
        let p_close = path_shared.clone();
        let cb_close = cb.clone();
        picker = picker.on_close(move |w, cx| {
            cb_close(ThemeEditorEvent::CloseColorPicker(p_close.clone()), w, cx);
        });
        let cb_add = cb.clone();
        picker = picker.on_add_color(move |c, w, cx| {
            cb_add(ThemeEditorEvent::AddPaletteColor(c), w, cx);
        });
        let cb_rm = cb.clone();
        picker = picker.on_remove_color(move |c, w, cx| {
            cb_rm(ThemeEditorEvent::RemovePaletteColor(c), w, cx);
        });
        let p_change = path_shared.clone();
        picker = picker.on_change(move |c, w, cx| {
            cb(
                ThemeEditorEvent::SetToken {
                    path: p_change.clone(),
                    value: TokenValue::Color(c),
                },
                w,
                cx,
            );
        });
    }

    let mut reset_btn = Button::icon_square("rotate-2")
        .id(SharedString::from(format!("te-reset-{path}")))
        .compact()
        .ghost()
        .tooltip(format!("Reset {path}"))
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event.clone() {
        let p_reset = path_shared;
        reset_btn = reset_btn.on_click(move |w, cx| {
            cb(ThemeEditorEvent::ResetToken(p_reset.clone()), w, cx);
        });
    }

    Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_medium()
        .theme(theme.clone())
        .child(
            div().flex_1().min_w(px(110.0)).overflow_hidden().child(
                Column::new()
                    .gap_none()
                    .theme(theme.clone())
                    .child(Text::new(label).sm().primary().theme(theme.clone()))
                    .child(
                        Text::new(path)
                            .xs()
                            .mono()
                            .muted()
                            .truncate()
                            .theme(theme.clone()),
                    ),
            ),
        )
        .child(
            div().flex_shrink_0().child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .child(picker)
                    .child(reset_btn),
            ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn number_token_row(
    label: &'static str,
    path: &'static str,
    value: f32,
    range: RangeInclusive<f32>,
    unit: &'static str,
    precision: usize,
    step: f32,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let path_shared: SharedString = path.into();
    let slider_id: ElementId = SharedString::from(format!("te-num-{path}")).into();
    let mut slider = Slider::new(slider_id, value, range)
        .label(label)
        .unit(unit)
        .precision(precision)
        .theme(theme.clone())
        .density(density);

    if let Some(cb) = on_event.clone() {
        let p = path_shared.clone();
        slider = slider.on_change(move |v, w, cx| {
            cb(
                ThemeEditorEvent::SetToken {
                    path: p.clone(),
                    value: TokenValue::Number(round_step(v, step)),
                },
                w,
                cx,
            );
        });
    }

    let mut reset_btn = Button::icon_square("rotate-2")
        .id(SharedString::from(format!("te-reset-{path}")))
        .compact()
        .ghost()
        .tooltip(format!("Reset {path}"))
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event.clone() {
        reset_btn = reset_btn.on_click(move |w, cx| {
            cb(ThemeEditorEvent::ResetToken(path_shared.clone()), w, cx);
        });
    }

    Row::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .child(div().flex_1().min_w_0().child(slider))
        .child(reset_btn)
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ThemeCardColors {
    bg: Color,
    hover_bg: Color,
    border: Color,
    title_fg: Color,
    meta_fg: Color,
}

fn resolve_theme_card_colors(card_theme: &Theme, selected: bool) -> ThemeCardColors {
    let panel_bg = card_theme
        .panel_surface_with_blur_fallback()
        .over(card_theme.canvas.bg);
    let bg = if selected {
        card_theme.button_active_bg().over(panel_bg)
    } else {
        panel_bg
    };
    let hover_bg = card_theme.button_hover_bg().over(panel_bg);
    let border = if selected {
        card_theme.accent
    } else {
        card_theme.panel_border().over(panel_bg)
    };
    let title_fg = if selected {
        card_theme.button.active_fg
    } else {
        card_theme.text.primary
    };
    let meta_fg = if selected {
        card_theme.button.active_fg.opacity(0.82)
    } else {
        card_theme.text.muted
    };
    ThemeCardColors {
        bg,
        hover_bg,
        border,
        title_fg,
        meta_fg,
    }
}

fn theme_list_card(
    item: &ThemeListItem,
    selected: bool,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let sizes = density.sizes();
    // Selected card previews live unsaved edits; inactive cards preview each theme's own tokens.
    let card_theme = if selected { theme } else { &item.theme };
    let colors = resolve_theme_card_colors(card_theme, selected);
    let swatches = card_theme.swatches();
    let small_r = px(card_theme.frame.radius(FrameTier::Small));
    let min_r = px(card_theme.frame.radius_min);
    let small_gap = px(card_theme.frame.gap(FrameTier::Small));
    let hover_bg = to_hsla(colors.hover_bg);

    let swatch_colors = [
        swatches.canvas_bg,
        swatches.panel_bg,
        swatches.text_primary,
        swatches.text_secondary,
    ];

    let mut swatch_row = div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(small_gap);
    for c in swatch_colors {
        swatch_row = swatch_row.child(
            div()
                .w(px(sizes.icon_xs))
                .h(px(sizes.icon_xs))
                .rounded(min_r)
                .bg(to_hsla(c))
                .border_1()
                .border_color(to_hsla(card_theme.border)),
        );
    }
    swatch_row = swatch_row.child(
        div()
            .w(px(sizes.icon_xs))
            .h(px(sizes.icon_xs))
            .rounded_full()
            .bg(to_hsla(swatches.accent))
            .border_1()
            .border_color(to_hsla(swatches.accent.mix(Color::BLACK, 0.2))),
    );

    let mut top_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(small_gap)
        .child(
            div().flex_1().min_w_0().child(
                Text::new(item.name.clone())
                    .sm()
                    .medium()
                    .color(colors.title_fg)
                    .truncate()
                    .theme(card_theme.clone()),
            ),
        );

    if item.source.is_builtin() {
        top_row = top_row.child(
            Icon::new("lock")
                .size(px(sizes.icon_xs))
                .color(colors.meta_fg)
                .theme(card_theme.clone()),
        );
    }

    let bottom_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(small_gap)
        .child(
            Text::new(card_theme.appearance.label())
                .xs()
                .nowrap()
                .color(colors.meta_fg)
                .theme(card_theme.clone()),
        )
        .child(swatch_row);

    let id = item.id.clone();
    let cb = on_event.clone();
    div()
        .id(SharedString::from(format!("te-item-{}", item.id)))
        .w_full()
        .px(px(sizes.inset_x_compact))
        .py(px(sizes.inset_icon_compact))
        .rounded(small_r)
        .bg(to_hsla(colors.bg))
        .border_1()
        .border_color(to_hsla(colors.border))
        .flex()
        .flex_col()
        .gap(small_gap)
        .cursor_pointer()
        .when(!selected, |d| d.hover(move |s| s.bg(hover_bg)))
        .when_some(cb, |d, f| {
            d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                f(ThemeEditorEvent::SelectTheme(id.clone()), w, cx);
            })
        })
        .child(top_row)
        .child(bottom_row)
        .into_any_element()
}

fn render_overview_section(
    props: &ThemeEditorProps,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = Vec::new();
    let sizes = density.sizes();

    if props.active_is_read_only {
        let mut dup_btn = Button::new("Duplicate to Edit & Save")
            .id("te-readonly-dup")
            .compact()
            .primary()
            .icon("copy")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event.clone() {
            dup_btn = dup_btn.on_click(move |w, cx| cb(ThemeEditorEvent::Duplicate, w, cx));
        }

        items.push(
            div()
                .w_full()
                .px(px(sizes.inset_x_compact))
                .py(px(sizes.inset_icon_compact))
                .rounded(px(theme.frame.radius(FrameTier::Small)))
                .bg(to_hsla(theme.accent.opacity(0.10)))
                .border_1()
                .border_color(to_hsla(theme.accent.opacity(0.35)))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(150.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(theme.frame.gap(FrameTier::Small)))
                        .child(
                            div().flex_shrink_0().child(
                                Icon::new("lock")
                                    .size(px(sizes.icon_small))
                                    .color(theme.accent)
                                    .theme(theme.clone()),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Text::new("Built-in themes load from assets/themes JSON. Edit that file and Reload, or Duplicate for a user copy.")
                                    .xs()
                                    .secondary()
                                    .theme(theme.clone()),
                            ),
                        ),
                )
                .child(div().flex_shrink_0().child(dup_btn))
                .into_any_element(),
        );
    }

    // Accent 27-color swatch grid + custom picker
    let accent_open = props
        .open_color_token
        .as_deref()
        .is_some_and(|p| p == "accent");
    let mut accent_picker = ColorPicker::new("te-accent-picker", theme.accent)
        .compact()
        .show_hex(true)
        .open(accent_open)
        .custom_colors(props.custom_palette_colors.clone())
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event.clone() {
        let cb1 = cb.clone();
        accent_picker = accent_picker.on_toggle_open(move |w, cx| {
            cb1(ThemeEditorEvent::ToggleColorPicker("accent".into()), w, cx);
        });
        let cb2 = cb.clone();
        accent_picker = accent_picker.on_close(move |w, cx| {
            cb2(ThemeEditorEvent::CloseColorPicker("accent".into()), w, cx);
        });
        let cb_add = cb.clone();
        accent_picker = accent_picker.on_add_color(move |c, w, cx| {
            cb_add(ThemeEditorEvent::AddPaletteColor(c), w, cx);
        });
        let cb_rm = cb.clone();
        accent_picker = accent_picker.on_remove_color(move |c, w, cx| {
            cb_rm(ThemeEditorEvent::RemovePaletteColor(c), w, cx);
        });
        accent_picker = accent_picker.on_change(move |c, w, cx| {
            cb(ThemeEditorEvent::SetAccent(c), w, cx);
        });
    }

    let mut swatch_grid = SwatchGrid::accent_palette("te-accent-grid", theme.accent)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event.clone() {
        swatch_grid = swatch_grid.on_select(move |c, w, cx| {
            cb(ThemeEditorEvent::SetAccent(c), w, cx);
        });
    }

    items.push(subsection_header(
        "Accent (27 Palette)",
        Some("Drives active tints"),
        theme,
    ));
    items.push(
        Row::new()
            .fill()
            .wrap()
            .justify_between()
            .theme(theme.clone())
            .child(Text::new("accent").xs().mono().muted().theme(theme.clone()))
            .child(accent_picker)
            .into_any_element(),
    );
    items.push(swatch_grid.into_any_element());
    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );

    // Core tokens
    items.push(subsection_header("Core & Canvas", None, theme));
    for (label, path, color) in [
        ("Primary Border", "border", theme.border),
        ("Canvas Background", "canvas.bg", theme.canvas.bg),
        ("Canvas Grid Dots", "canvas.grid", theme.canvas.grid),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Text Hierarchy", None, theme));
    for (label, path, color) in [
        ("Text Primary", "text.primary", theme.text.primary),
        ("Text Secondary", "text.secondary", theme.text.secondary),
        ("Text Muted", "text.muted", theme.text.muted),
        ("Text Active", "text.active", theme.text.active),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header(
        "WCAG AA Contrast Audit",
        Some("Target ≥ 4.5:1 primary"),
        theme,
    ));
    let mut contrast_row = Row::new().wrap().gap_medium().theme(theme.clone());
    for (name, bg) in [
        ("Canvas", theme.canvas.bg),
        (
            "Panel",
            theme
                .panel_surface_with_blur_fallback()
                .over(theme.canvas.bg),
        ),
        ("Modal", theme.modal_surface().over(theme.canvas.bg)),
    ] {
        let ratio = Color::contrast_ratio(theme.text.primary, bg);
        contrast_row = contrast_row.child(
            Badge::new(format!("{name}: {ratio:.1}:1"))
                .icon(if ratio >= 4.5 {
                    "check"
                } else {
                    "alert-triangle"
                })
                .color(if ratio >= 4.5 {
                    theme.status.success
                } else {
                    theme.status.warning
                })
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }
    items.push(contrast_row.into_any_element());
    items
}

fn render_surfaces_section(
    props: &ThemeEditorProps,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = vec![
        subsection_header(
            "Panel & Glass Translucency",
            Some("panel.blur uses translucent fallback until Phase 2–3"),
            theme,
        ),
        color_token_row(
            "Panel Background",
            "panel.bg",
            theme.panel.bg,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Panel Opacity",
            "panel.opacity",
            theme.panel.opacity,
            0.3..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Panel Blur (fallback)",
            "panel.blur",
            theme.panel.blur,
            0.0..=40.0,
            "px",
            0,
            1.0,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Panel Border",
            "panel.border",
            theme.panel.border,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Panel Border Opacity",
            "panel.border_opacity",
            theme.panel.border_opacity,
            0.0..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
        subsection_header("Floating Islands & Bars", None, theme),
        number_token_row(
            "Floating Opacity",
            "floating.opacity",
            theme.floating.opacity,
            0.3..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Floating Border",
            "floating.border",
            theme.floating.border,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Floating Border Opacity",
            "floating.border_opacity",
            theme.floating.border_opacity,
            0.0..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
    ];
    for (label, path, color) in [
        ("Toolbar Background", "toolbar.bg", theme.toolbar_bg),
        ("Snackbar Background", "snackbar.bg", theme.snackbar_bg),
        (
            "Titlebar Button Hover",
            "titlebar.button_hover_bg",
            theme.titlebar_button_hover_bg,
        ),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Modal & Backdrop Overlay", None, theme));
    items.push(color_token_row(
        "Modal Background",
        "modal.bg",
        theme.modal.bg,
        props,
        on_event,
        theme,
        density,
    ));
    items.push(number_token_row(
        "Modal Opacity",
        "modal.opacity",
        theme.modal.opacity,
        0.3..=1.0,
        "",
        2,
        0.01,
        on_event,
        theme,
        density,
    ));
    items.push(color_token_row(
        "Modal Border",
        "modal.border",
        theme.modal.border,
        props,
        on_event,
        theme,
        density,
    ));
    items.push(number_token_row(
        "Modal Border Opacity",
        "modal.border_opacity",
        theme.modal.border_opacity,
        0.0..=1.0,
        "",
        2,
        0.01,
        on_event,
        theme,
        density,
    ));
    items.push(color_token_row(
        "Overlay Backdrop Color",
        "overlay.color",
        theme.overlay.color,
        props,
        on_event,
        theme,
        density,
    ));
    items.push(number_token_row(
        "Overlay Backdrop Opacity",
        "overlay.backdrop_opacity",
        theme.overlay.backdrop_opacity,
        0.0..=1.0,
        "",
        2,
        0.01,
        on_event,
        theme,
        density,
    ));

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Input Fields", None, theme));
    for (label, path, color) in [
        ("Field Background", "field.bg", theme.field.bg),
        ("Field Border", "field.border", theme.field.border),
        ("Field Hover Tint", "field.hover_bg", theme.field.hover_bg),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }
    items
}

fn render_controls_section(
    props: &ThemeEditorProps,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = vec![
        subsection_header("Button States", None, theme),
        color_token_row(
            "Button Background",
            "button.bg",
            theme.button.bg,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Button Bg Opacity",
            "button.bg_opacity",
            theme.button.bg_opacity,
            0.0..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Button Hover Bg",
            "button.hover_bg",
            theme.button.hover_bg,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Button Hover Bg Opacity",
            "button.hover_bg_opacity",
            theme.button.hover_bg_opacity,
            0.0..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Button Active Bg",
            "button.active_bg",
            theme.button.active_bg,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Button Active Bg Opacity",
            "button.active_bg_opacity",
            theme.button.active_bg_opacity,
            0.0..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
    ];
    for (label, path, color) in [
        (
            "Button Idle Border",
            "button.border_idle",
            theme.button.border_idle,
        ),
        (
            "Button Hover Border",
            "button.border_hover",
            theme.button.border_hover,
        ),
        (
            "Button Active Border",
            "button.border_active",
            theme.button.border_active,
        ),
        (
            "Button Idle Foreground",
            "button.idle_fg",
            theme.button.idle_fg,
        ),
        (
            "Button Active Foreground",
            "button.active_fg",
            theme.button.active_fg,
        ),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Button Danger", None, theme));
    for (label, path, color) in [
        (
            "Danger Foreground",
            "button.danger_fg",
            theme.button.danger_fg,
        ),
        (
            "Danger Idle Border",
            "button.danger_border_idle",
            theme.button.danger_border_idle,
        ),
        (
            "Danger Hover Bg",
            "button.danger_hover_bg",
            theme.button.danger_hover_bg,
        ),
        (
            "Danger Hover Border",
            "button.danger_border_hover",
            theme.button.danger_border_hover,
        ),
        (
            "Danger Active Bg",
            "button.danger_active_bg",
            theme.button.danger_active_bg,
        ),
        (
            "Danger Hover Foreground",
            "button.danger_hover_fg",
            theme.button.danger_hover_fg,
        ),
        (
            "Danger Active Foreground",
            "button.danger_active_fg",
            theme.button.danger_active_fg,
        ),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Slider, Switch & Scrollbar", None, theme));
    items.push(color_token_row(
        "Slider Active Track",
        "slider.active_bg",
        theme.slider.active_bg,
        props,
        on_event,
        theme,
        density,
    ));
    items.push(color_token_row(
        "Slider Thumb Fill",
        "slider.thumb_bg",
        theme.slider.thumb_bg,
        props,
        on_event,
        theme,
        density,
    ));
    items.push(number_token_row(
        "Slider Thumb Radius",
        "slider.thumb_radius",
        theme.slider.thumb_radius.min(16.0),
        0.0..=16.0,
        "px",
        0,
        1.0,
        on_event,
        theme,
        density,
    ));
    items.push(color_token_row(
        "Switch Active Track",
        "switch.active_bg",
        theme.switch_active_bg,
        props,
        on_event,
        theme,
        density,
    ));
    for (label, path, color) in [
        ("Scrollbar Track", "scrollbar.track", theme.scrollbar.track),
        ("Scrollbar Thumb", "scrollbar.thumb", theme.scrollbar.thumb),
        (
            "Scrollbar Thumb Hover",
            "scrollbar.thumb_hover",
            theme.scrollbar.thumb_hover,
        ),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Vector Axes", None, theme));
    for (label, path, color) in [
        ("Vector Axis X", "vector.x", theme.vector.x),
        ("Vector Axis Y", "vector.y", theme.vector.y),
        ("Vector Axis Z", "vector.z", theme.vector.z),
        ("Vector Axis W", "vector.w", theme.vector.w),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }
    items
}

fn render_canvas_nodes_section(
    props: &ThemeEditorProps,
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = vec![
        subsection_header("Selection Handles", None, theme),
        color_token_row(
            "Handle Color",
            "handle.handle_color",
            theme.handle.handle_color,
            props,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Handle Border",
            "handle.handle_border",
            theme.handle.handle_border,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Selection Stroke Width",
            "handle.selection_width",
            theme.handle.selection_width,
            1.0..=4.0,
            "px",
            1,
            0.5,
            on_event,
            theme,
            density,
        ),
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
        subsection_header("Node Wires & Driven State", None, theme),
        color_token_row(
            "Wire Color",
            "node.wire",
            theme.node.wire,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Wire Opacity",
            "node.wire_opacity",
            theme.node.wire_opacity,
            0.1..=1.0,
            "",
            2,
            0.01,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Wire Drag Preview",
            "node.wire_preview",
            theme.node.wire_preview,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Wire Stroke Width",
            "node.wire_width",
            theme.node.wire_width,
            1.0..=4.0,
            "px",
            1,
            0.5,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Driven Property Foreground",
            "node.driven_fg",
            theme.node.driven_fg,
            props,
            on_event,
            theme,
            density,
        ),
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
        subsection_header("Socket Stack", None, theme),
        color_token_row(
            "Stack Background",
            "node.socket_stack.bg",
            theme.node.socket_stack.bg,
            props,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Stack Border",
            "node.socket_stack.border",
            theme.node.socket_stack.border,
            props,
            on_event,
            theme,
            density,
        ),
        color_token_row(
            "Active Socket Border",
            "node.socket_stack.active_border",
            theme.node.socket_stack.active_border,
            props,
            on_event,
            theme,
            density,
        ),
        number_token_row(
            "Stack Width",
            "node.socket_stack.width",
            theme.node.socket_stack.width,
            7.0..=20.0,
            "px",
            0,
            1.0,
            on_event,
            theme,
            density,
        ),
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
        subsection_header("Socket Type Colors", None, theme),
    ];
    for (label, path, color) in [
        (
            "Number Socket",
            "node.socket.number",
            theme.node.socket.number,
        ),
        ("Text Socket", "node.socket.text", theme.node.socket.text),
        ("Color Socket", "node.socket.color", theme.node.socket.color),
        ("Image Socket", "node.socket.image", theme.node.socket.image),
        ("Vec2 Socket", "node.socket.vec2", theme.node.socket.vec2),
        ("Bool Socket", "node.socket.bool", theme.node.socket.bool),
        ("Path Socket", "node.socket.path", theme.node.socket.path),
        ("Style Socket", "node.socket.style", theme.node.socket.style),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Status Semantics", None, theme));
    for (label, path, color) in [
        ("Success", "status.success", theme.status.success),
        ("Warning", "status.warning", theme.status.warning),
        ("Error", "status.error", theme.status.error),
        ("Info", "status.info", theme.status.info),
    ] {
        items.push(color_token_row(
            label, path, color, props, on_event, theme, density,
        ));
    }
    items
}

fn render_shadows_section(
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = Vec::new();
    items.push(subsection_header(
        "Shadow Opacities",
        Some("Applied across Dock, Floating, Modal & Buttons"),
        theme,
    ));
    items.push(number_token_row(
        "Panel Shadow Opacity",
        "panel_shadow_opacity",
        theme.panel_shadow_opacity,
        0.0..=0.8,
        "",
        2,
        0.01,
        on_event,
        theme,
        density,
    ));
    items.push(number_token_row(
        "Button Shadow Opacity",
        "button.shadow_opacity",
        theme.button.shadow_opacity,
        0.0..=0.5,
        "",
        2,
        0.01,
        on_event,
        theme,
        density,
    ));

    for (title, x_path, x_val, y_path, y_val, blur_path, blur_val) in [
        (
            "Dock Elevation",
            "shadow.dock_x",
            theme.shadow.dock_x,
            "shadow.dock_y",
            theme.shadow.dock_y,
            "shadow.dock_blur",
            theme.shadow.dock_blur,
        ),
        (
            "Floating Elevation",
            "shadow.floating_x",
            theme.shadow.floating_x,
            "shadow.floating_y",
            theme.shadow.floating_y,
            "shadow.floating_blur",
            theme.shadow.floating_blur,
        ),
        (
            "Modal Elevation",
            "shadow.modal_x",
            theme.shadow.modal_x,
            "shadow.modal_y",
            theme.shadow.modal_y,
            "shadow.modal_blur",
            theme.shadow.modal_blur,
        ),
    ] {
        items.push(
            Divider::horizontal()
                .theme(theme.clone())
                .into_any_element(),
        );
        items.push(subsection_header(title, None, theme));
        items.push(number_token_row(
            "Offset X",
            x_path,
            x_val,
            -16.0..=16.0,
            "px",
            0,
            1.0,
            on_event,
            theme,
            density,
        ));
        items.push(number_token_row(
            "Offset Y",
            y_path,
            y_val,
            -16.0..=16.0,
            "px",
            0,
            1.0,
            on_event,
            theme,
            density,
        ));
        items.push(number_token_row(
            "Blur Radius",
            blur_path,
            blur_val,
            0.0..=80.0,
            "px",
            0,
            1.0,
            on_event,
            theme,
            density,
        ));
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header("Live Elevation Preview", None, theme));

    let mut preview_row = Row::new().fill().wrap().gap_large().theme(theme.clone());
    for (label, elev, spec) in [
        ("Dock", Elevation::Dock, theme.shadow(Elevation::Dock)),
        (
            "Floating",
            Elevation::Floating,
            theme.shadow(Elevation::Floating),
        ),
        ("Modal", Elevation::Modal, theme.shadow(Elevation::Modal)),
    ] {
        preview_row = preview_row.child(
            div().flex_1().min_w(px(110.0)).child(
                Frame::large()
                    .surface(match elev {
                        Elevation::Dock => SurfaceKind::Panel,
                        Elevation::Floating => SurfaceKind::Floating,
                        Elevation::Modal => SurfaceKind::Modal,
                    })
                    .elevation(elev)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(label)
                            .sm()
                            .semibold()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new(format!(
                            "({:.0}, {:.0}) blur {:.0}",
                            spec.x, spec.y, spec.blur
                        ))
                        .xs()
                        .mono()
                        .muted()
                        .theme(theme.clone()),
                    ),
            ),
        );
    }
    items.push(preview_row.into_any_element());
    items
}

fn render_frame_section(
    on_event: &Option<ThemeEventCallback>,
    theme: &Theme,
    density: Density,
) -> Vec<AnyElement> {
    let mut items = Vec::new();
    let sizes = density.sizes();
    let rules = theme.frame.rules();
    let violations = theme.frame.validate();

    items.push(
        Row::new()
            .fill()
            .wrap()
            .justify_between()
            .theme(theme.clone())
            .child(
                Text::new("Global Frame System")
                    .sm()
                    .semibold()
                    .secondary()
                    .theme(theme.clone()),
            )
            .child(
                Badge::new("Shared app-wide · R_outer = R_inner + padding")
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            )
            .into_any_element(),
    );

    if !violations.is_empty() {
        let msg = violations
            .first()
            .map(ToString::to_string)
            .unwrap_or_default();
        let mut fix_btn = Button::new("Auto-Fix Curves")
            .id("te-frame-autofix")
            .compact()
            .primary()
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event.clone() {
            fix_btn = fix_btn.on_click(move |w, cx| cb(ThemeEditorEvent::AutoFixFrame, w, cx));
        }

        items.push(
            div()
                .w_full()
                .px(px(sizes.inset_x_compact))
                .py(px(sizes.inset_icon_compact))
                .rounded(px(theme.frame.radius(FrameTier::Small)))
                .bg(to_hsla(theme.status.warning.opacity(0.14)))
                .border_1()
                .border_color(to_hsla(theme.status.warning.opacity(0.5)))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .child(
                    div().flex_1().min_w(px(150.0)).child(
                        Column::new()
                            .fill()
                            .gap_none()
                            .theme(theme.clone())
                            .child(
                                Text::new("Nested Curves mismatch in loaded JSON")
                                    .sm()
                                    .semibold()
                                    .color(theme.status.warning)
                                    .theme(theme.clone()),
                            )
                            .child(Text::new(msg).xs().muted().theme(theme.clone())),
                    ),
                )
                .child(div().flex_shrink_0().child(fix_btn))
                .into_any_element(),
        );
    }

    // Only the 4 rule inputs — Medium and Large radii derive automatically.
    let rule_sliders = [
        (
            "Small Radius (base)",
            "small_radius",
            rules.small_radius,
            0.0..=16.0,
        ),
        (
            "Medium Padding / Gap",
            "medium_padding",
            rules.medium_padding,
            0.0..=12.0,
        ),
        (
            "Large Padding / Gap",
            "large_padding",
            rules.large_padding,
            0.0..=20.0,
        ),
        (
            "Minimum Radius Floor",
            "radius_min",
            rules.radius_min,
            0.0..=8.0,
        ),
    ];

    for (label, key, val, range) in rule_sliders {
        let mut slider = Slider::new(SharedString::from(format!("te-frame-{key}")), val, range)
            .label(label)
            .unit("px")
            .precision(0)
            .theme(theme.clone())
            .density(density);

        if let Some(cb) = on_event.clone() {
            slider = slider.on_change(move |v, w, cx| {
                let mut next = rules;
                let rounded = v.round();
                match key {
                    "small_radius" => next.small_radius = rounded,
                    "medium_padding" => next.medium_padding = rounded,
                    "large_padding" => next.large_padding = rounded,
                    _ => next.radius_min = rounded,
                }
                cb(ThemeEditorEvent::SetFrameRules(next), w, cx);
            });
        }
        items.push(slider.into_any_element());
    }

    items.push(
        Divider::horizontal()
            .theme(theme.clone())
            .into_any_element(),
    );
    items.push(subsection_header(
        "Derived Frame Tokens",
        Some("Auto-computed, never per-component"),
        theme,
    ));

    let derived_rows = [
        (
            "Large Frame",
            format!(
                "R {:.0} = {:.0} + {:.0} · pad/gap {:.0}px",
                theme.frame.large.radius,
                theme.frame.medium.radius,
                theme.frame.large.padding,
                theme.frame.large.padding,
            ),
        ),
        (
            "Medium Frame",
            format!(
                "R {:.0} = {:.0} + {:.0} · pad/gap {:.0}px",
                theme.frame.medium.radius,
                theme.frame.small.radius,
                theme.frame.medium.padding,
                theme.frame.medium.padding,
            ),
        ),
        (
            "Small Frame",
            format!(
                "R {:.0}px · gap {:.0}px",
                theme.frame.small.radius,
                theme.frame.gap(FrameTier::Small),
            ),
        ),
        ("Minimum Radius", format!("{:.0}px", theme.frame.radius_min)),
    ];

    for (tier, formula) in derived_rows {
        items.push(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .justify_between()
                .theme(theme.clone())
                .child(Text::new(tier).sm().primary().theme(theme.clone()))
                .child(Text::new(formula).xs().mono().muted().theme(theme.clone()))
                .into_any_element(),
        );
    }

    // Live nested frame diagram
    let nested_preview = Frame::large()
        .surface(SurfaceKind::Panel)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .transparent()
                .row()
                .align_center()
                .justify_between()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(format!("Large R={:.0}", theme.frame.large.radius))
                        .xs()
                        .mono()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new("Nested Curves")
                        .color(theme.status.success)
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(format!("Medium R={:.0}", theme.frame.medium.radius))
                        .xs()
                        .mono()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Frame::small()
                        .surface(SurfaceKind::Floating)
                        .bordered(true)
                        .row()
                        .align_center()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            div()
                                .px(px(sizes.inset_x_compact))
                                .h(px(sizes.chip))
                                .flex()
                                .items_center()
                                .child(
                                    Text::new(format!("Small R={:.0}", theme.frame.small.radius))
                                        .xs()
                                        .mono()
                                        .primary()
                                        .theme(theme.clone()),
                                ),
                        ),
                ),
        );
    items.push(nested_preview.into_any_element());

    let mut reset_frame_btn = Button::new("Reset Frame Defaults (18 / 10 / 6)")
        .id("te-frame-reset")
        .compact()
        .icon("rotate-2")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event.clone() {
        reset_frame_btn =
            reset_frame_btn.on_click(move |w, cx| cb(ThemeEditorEvent::ResetFrame, w, cx));
    }
    items.push(
        Row::new()
            .fill()
            .wrap()
            .justify_between()
            .theme(theme.clone())
            .child(div())
            .child(reset_frame_btn)
            .into_any_element(),
    );

    items
}

impl RenderOnce for ThemeEditor {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let props = self.props;
        let on_event = self.on_event;
        let sizes = density.sizes();

        // 1. Top Bar: Theme name, Light/Dark, status badge + Save/Duplicate/Load/Reload/Reset/Delete
        let mut name_input = TextInput::new("te-theme-name", props.theme_name_draft.clone())
            .icon("edit")
            .placeholder("Theme name…")
            .compact()
            .disabled(props.active_is_read_only)
            .theme(theme.clone())
            .density(density);
        if let Some(fh) = self.name_focus {
            name_input = name_input.focus_handle(fh);
        }
        if !props.active_is_read_only
            && let Some(ref cb) = on_event
        {
            let cb_ch = cb.clone();
            name_input = name_input.on_change(move |s, w, cx| {
                cb_ch(ThemeEditorEvent::NameDraftChanged(s), w, cx);
            });
            let cb_sub = cb.clone();
            name_input = name_input.on_submit(move |s, w, cx| {
                cb_sub(ThemeEditorEvent::RenameCommit(s), w, cx);
            });
            let cb_blur = cb.clone();
            name_input = name_input.on_blur(move |s, w, cx| {
                cb_blur(ThemeEditorEvent::RenameCommit(s), w, cx);
            });
        }

        let mut light_btn = Button::new("Light")
            .id("te-app-light")
            .compact()
            .icon("sun")
            .selected(!theme.appearance.is_dark())
            .theme(theme.clone())
            .density(density);
        let mut dark_btn = Button::new("Dark")
            .id("te-app-dark")
            .compact()
            .icon("moon")
            .selected(theme.appearance.is_dark())
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let cb_l = cb.clone();
            light_btn = light_btn.on_click(move |w, cx| {
                cb_l(ThemeEditorEvent::SetAppearance(Appearance::Light), w, cx);
            });
            let cb_d = cb.clone();
            dark_btn = dark_btn.on_click(move |w, cx| {
                cb_d(ThemeEditorEvent::SetAppearance(Appearance::Dark), w, cx);
            });
        }

        let status_badge = if props.active_is_read_only {
            if props.is_dirty {
                Badge::new("Built-in · Customized")
                    .icon("edit")
                    .color(theme.status.warning)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density)
            } else {
                Badge::new("Built-in")
                    .icon("lock")
                    .filled(true)
                    .theme(theme.clone())
                    .density(density)
            }
        } else if props.is_dirty {
            Badge::new("User · Modified")
                .icon("edit")
                .color(theme.status.warning)
                .filled(true)
                .theme(theme.clone())
                .density(density)
        } else {
            Badge::new("User · Saved")
                .icon("check")
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density)
        };

        let top_identity_row = Row::new()
            .fill()
            .wrap()
            .justify_between()
            .gap_medium()
            .theme(theme.clone())
            .child(div().flex_1().min_w(px(140.0)).child(name_input))
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .child(light_btn)
                    .child(dark_btn),
            )
            .child(status_badge);

        let save_label = if props.active_is_read_only {
            "Save Copy"
        } else {
            "Save"
        };
        let mut save_btn = Button::new(save_label)
            .id("te-act-save")
            .compact()
            .icon("device-floppy")
            .theme(theme.clone())
            .density(density);
        if props.is_dirty {
            save_btn = save_btn.primary();
        }
        let mut save_as_btn = Button::new("Save As…")
            .id("te-act-save-as")
            .compact()
            .icon("file-export")
            .theme(theme.clone())
            .density(density);
        let mut dup_btn = Button::new("Duplicate")
            .id("te-act-dup")
            .compact()
            .icon("copy")
            .theme(theme.clone())
            .density(density);
        let mut load_btn = Button::new("Load…")
            .id("te-act-load")
            .compact()
            .icon("file-import")
            .theme(theme.clone())
            .density(density);
        let mut reload_btn = Button::new("Reload")
            .id("te-act-reload")
            .compact()
            .icon("refresh")
            .theme(theme.clone())
            .density(density);
        let mut reset_btn = Button::new("Reset")
            .id("te-act-reset")
            .compact()
            .icon("rotate-2")
            .disabled(!props.is_dirty)
            .theme(theme.clone())
            .density(density);
        let mut delete_btn = Button::new("Delete")
            .id("te-act-delete")
            .compact()
            .icon("trash")
            .danger(true)
            .disabled(props.active_is_read_only)
            .theme(theme.clone())
            .density(density);

        if let Some(ref cb) = on_event {
            let c1 = cb.clone();
            save_btn = save_btn.on_click(move |w, cx| c1(ThemeEditorEvent::Save, w, cx));
            let c2 = cb.clone();
            save_as_btn = save_as_btn.on_click(move |w, cx| c2(ThemeEditorEvent::SaveAs, w, cx));
            let c3 = cb.clone();
            dup_btn = dup_btn.on_click(move |w, cx| c3(ThemeEditorEvent::Duplicate, w, cx));
            let c4 = cb.clone();
            load_btn = load_btn.on_click(move |w, cx| c4(ThemeEditorEvent::LoadFile, w, cx));
            let c5 = cb.clone();
            reload_btn = reload_btn.on_click(move |w, cx| c5(ThemeEditorEvent::Reload, w, cx));
            let c6 = cb.clone();
            reset_btn = reset_btn.on_click(move |w, cx| c6(ThemeEditorEvent::ResetTheme, w, cx));
            let c7 = cb.clone();
            delete_btn = delete_btn.on_click(move |w, cx| c7(ThemeEditorEvent::Delete, w, cx));
        }

        let actions_row = Row::new()
            .wrap()
            .gap_small()
            .theme(theme.clone())
            .child(save_btn)
            .child(save_as_btn)
            .child(dup_btn)
            .child(load_btn)
            .child(reload_btn)
            .child(reset_btn)
            .child(delete_btn);

        let top_bar = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(top_identity_row)
            .child(actions_row);

        // 2. Left Column: Built-in + User Themes List
        let builtins: Vec<&ThemeListItem> = props
            .themes
            .iter()
            .filter(|t| t.source.is_builtin())
            .collect();
        let users: Vec<&ThemeListItem> =
            props.themes.iter().filter(|t| t.source.is_user()).collect();

        let mut list_scroll = div()
            .id("theme-editor-list-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        list_scroll = list_scroll.child(
            Text::new("BUILT-IN")
                .xs()
                .semibold()
                .muted()
                .theme(theme.clone()),
        );
        for item in builtins {
            let selected = props
                .active_theme_id
                .as_ref()
                .is_some_and(|id| id == &item.id);
            list_scroll =
                list_scroll.child(theme_list_card(item, selected, &on_event, &theme, density));
        }

        list_scroll = list_scroll
            .child(Divider::horizontal().theme(theme.clone()))
            .child(
                Text::new("USER THEMES")
                    .xs()
                    .semibold()
                    .muted()
                    .theme(theme.clone()),
            );
        if users.is_empty() {
            list_scroll = list_scroll.child(
                Text::new("No saved user themes yet. Duplicate a preset or Load a JSON file.")
                    .xs()
                    .muted()
                    .theme(theme.clone()),
            );
        } else {
            for item in users {
                let selected = props
                    .active_theme_id
                    .as_ref()
                    .is_some_and(|id| id == &item.id);
                list_scroll =
                    list_scroll.child(theme_list_card(item, selected, &on_event, &theme, density));
            }
        }

        let list_handle = _window
            .use_keyed_state(
                gpui::SharedString::from("theme-editor-list-scroll-handle"),
                cx,
                |_, _| gpui::ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let list_scroll = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
                list_scroll
                    .track_scroll(&list_handle)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    }),
            )
            .child(
                gpui_duckx_primitives::ScrollEdgeFade::vertical(&list_handle)
                    .surface(SurfaceKind::Field)
                    .theme(theme.clone())
                    .density(density),
            );

        let mut left_col = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .width(px(resolved_list_width(self.available_width, density)))
            .fill_height()
            .min_h_0()
            .theme(theme.clone())
            .density(density)
            .child(
                Row::new()
                    .fill()
                    .justify_between()
                    .theme(theme.clone())
                    .child(
                        Text::new("Themes")
                            .sm()
                            .semibold()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Badge::new(format!("{}", props.themes.len()))
                            .filled(true)
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .child(Divider::horizontal().theme(theme.clone()))
            .child(list_scroll);

        if let Some(ref dir) = props.user_themes_dir {
            let mut open_dir_btn = Button::icon_square("folder-open")
                .id("te-open-folder")
                .compact()
                .tooltip("Open user themes folder")
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let c = cb.clone();
                open_dir_btn =
                    open_dir_btn.on_click(move |w, cx| c(ThemeEditorEvent::OpenUserFolder, w, cx));
            }

            left_col = left_col
                .child(Divider::horizontal().theme(theme.clone()))
                .child(
                    Row::new()
                        .fill()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .child(
                            div().flex_1().min_w_0().child(
                                Text::new(dir.clone())
                                    .xs()
                                    .mono()
                                    .muted()
                                    .truncate()
                                    .theme(theme.clone()),
                            ),
                        )
                        .child(open_dir_btn),
                );
        }

        // 3. Right Column: Section Tabs + Token / Global Frame Editor
        let mut section_tabs = Row::new().wrap().gap_small().theme(theme.clone());
        for section in ThemeEditorSection::ALL {
            let mut btn = Button::new(section.label())
                .id(SharedString::from(format!("te-sec-{}", section.label())))
                .compact()
                .icon(section.icon())
                .selected(props.active_section == section)
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let c = cb.clone();
                btn = btn.on_click(move |w, cx| c(ThemeEditorEvent::SelectSection(section), w, cx));
            }
            section_tabs = section_tabs.child(btn);
        }

        let section_children = match props.active_section {
            ThemeEditorSection::Overview => {
                render_overview_section(&props, &on_event, &theme, density)
            }
            ThemeEditorSection::Surfaces => {
                render_surfaces_section(&props, &on_event, &theme, density)
            }
            ThemeEditorSection::Controls => {
                render_controls_section(&props, &on_event, &theme, density)
            }
            ThemeEditorSection::CanvasNodes => {
                render_canvas_nodes_section(&props, &on_event, &theme, density)
            }
            ThemeEditorSection::Shadows => render_shadows_section(&on_event, &theme, density),
            ThemeEditorSection::Frame => render_frame_section(&on_event, &theme, density),
        };

        let tokens_scroll = div()
            .id("theme-editor-tokens-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .pr(px(theme.frame.gap(FrameTier::Medium)))
            .flex()
            .flex_col()
            .gap(px(theme.frame.large.padding))
            .children(section_children);

        let tokens_handle = _window
            .use_keyed_state(
                gpui::SharedString::from("theme-editor-tokens-scroll-handle"),
                cx,
                |_, _| gpui::ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let tokens_scroll = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
                tokens_scroll
                    .track_scroll(&tokens_handle)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    }),
            )
            .child(
                gpui_duckx_primitives::ScrollEdgeFade::vertical(&tokens_handle)
                    .surface(SurfaceKind::Field)
                    .theme(theme.clone())
                    .density(density),
            );

        let right_col = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .flex_1()
            .min_w_0()
            .fill_height()
            .min_h_0()
            .theme(theme.clone())
            .density(density)
            .child(section_tabs)
            .child(Divider::horizontal().theme(theme.clone()))
            .child(tokens_scroll);

        let mut body_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .gap(px(theme.frame.gap(FrameTier::Large)))
            .child(div().flex_shrink_0().h_full().min_h_0().child(left_col))
            .child(right_col);
        if self.fill_height {
            body_row = body_row.flex_1().min_h_0();
        } else {
            body_row = body_row.h(self.body_height);
        }

        let status_bar = props.status_message.map(|status| {
            let color = if status.is_error {
                theme.status.error
            } else {
                theme.status.success
            };
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .row()
                .align_center()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Icon::new(if status.is_error {
                        "alert-triangle"
                    } else {
                        "check"
                    })
                    .size(px(sizes.icon_small))
                    .color(color)
                    .theme(theme.clone()),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Text::new(status.text)
                            .xs()
                            .color(if status.is_error {
                                theme.status.error
                            } else {
                                theme.text.secondary
                            })
                            .truncate()
                            .theme(theme.clone()),
                    ),
                )
        });

        if self.framed {
            let mut shell = Frame::large()
                .surface(SurfaceKind::Panel)
                .elevation(Elevation::Dock)
                .fill_width()
                .theme(theme)
                .density(density)
                .child(top_bar)
                .child(body_row);
            if self.fill_height {
                shell = shell.fill_height();
            }
            if let Some(bar) = status_bar {
                shell = shell.child(bar);
            }
            let wrap = if self.fill_height {
                div().size_full()
            } else {
                div().w_full()
            };
            wrap.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(shell)
                .into_any_element()
        } else if self.fill_height {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(theme.frame.gap(FrameTier::Large)))
                .child(top_bar)
                .child(body_row)
                .when_some(status_bar, |d, bar| d.child(bar))
                .into_any_element()
        } else {
            let mut col = Column::new()
                .fill()
                .gap_large()
                .theme(theme)
                .density(density)
                .child(top_bar)
                .child(body_row);
            if let Some(bar) = status_bar {
                col = col.child(bar);
            }
            col.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;
    use gpui_duckx_theme::{Color, Density, ThemeCatalog, builtin_presets};

    use super::{
        ThemeEditorProps, ThemeListItem, resolve_theme_card_colors, resolved_list_width,
    };

    #[test]
    fn resolved_list_width_narrows_for_compact_dialogs() {
        assert_eq!(resolved_list_width(None, Density::Desktop), 196.0);
        assert_eq!(resolved_list_width(Some(px(422.0)), Density::Desktop), 144.0);
        assert!(422.0 - resolved_list_width(Some(px(422.0)), Density::Desktop) >= 260.0);
        assert!(resolved_list_width(Some(px(520.0)), Density::Desktop) < 244.0);
        assert_eq!(resolved_list_width(Some(px(862.0)), Density::Desktop), 196.0);

        assert_eq!(resolved_list_width(None, Density::Touch), 220.0);
        assert_eq!(resolved_list_width(Some(px(422.0)), Density::Touch), 168.0);
        assert!(resolved_list_width(Some(px(520.0)), Density::Touch) < 244.0);
        assert_eq!(resolved_list_width(Some(px(862.0)), Density::Touch), 224.0);
    }

    #[test]
    fn theme_editor_props_defaults_to_duckx_light() {
        let props = ThemeEditorProps::default();
        assert_eq!(
            props.active_theme_id.as_deref(),
            Some("builtin:duckx-light")
        );
        assert_eq!(props.theme_name_draft.as_ref(), "Duckx Light");
    }

    #[test]
    fn theme_list_item_from_entry_preserves_theme() {
        let catalog = ThemeCatalog::builtins_only();
        for entry in catalog.entries() {
            let item = ThemeListItem::from_entry(entry);
            assert_eq!(item.theme, entry.theme);
            assert_eq!(item.swatches, entry.swatches());
        }
    }

    #[test]
    fn theme_card_colors_match_each_themes_tokens_and_contrast() {
        let presets = builtin_presets();
        for preset in &presets {
            for selected in [false, true] {
                let colors = resolve_theme_card_colors(preset, selected);
                assert!(
                    colors.bg.a >= 0.99,
                    "{} (selected={selected}) card bg should composite opaque, got a={}",
                    preset.name,
                    colors.bg.a
                );
                assert!(
                    colors.hover_bg.a >= 0.99,
                    "{} (selected={selected}) card hover_bg should composite opaque, got a={}",
                    preset.name,
                    colors.hover_bg.a
                );
                let ratio = Color::contrast_ratio(colors.title_fg, colors.bg);
                assert!(
                    ratio >= 4.5,
                    "{} (selected={selected}) card title contrast {ratio:.2} < 4.5",
                    preset.name
                );
            }
        }

        let light = resolve_theme_card_colors(&presets[0], false);
        let dark = resolve_theme_card_colors(&presets[1], false);
        assert_ne!(light.bg, dark.bg);
        assert_ne!(light.title_fg, dark.title_fg);
    }
}
