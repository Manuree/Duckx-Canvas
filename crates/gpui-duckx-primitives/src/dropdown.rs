//! Dropdown list / select primitive (`Small` field trigger + `Large -> Medium -> Small` floating
//! anchored popover, DESIGN.md §3, §9.1).

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, FocusHandle, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, RenderOnce, ScrollHandle, SharedString, Styled, Window, anchored, canvas, deferred,
    div, point, px,
};
use gpui_duckx_theme::{Color, Density, FrameTier, MotionDuration, TextSize, Theme, layout};

use crate::activatable_press::{remember_activatable_hitbox, stop_outside_press};
use crate::icon::{Icon, IconVariant};
use crate::inputs::TextInput;
use crate::layout::{Divider, Row};
use crate::motion::{SlideDirection, motion_duration, use_presence, with_presence_motion};
use crate::panel::Frame;
use crate::text::Text;
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla, transparent_hsla};

const DEFAULT_MIN_MENU_WIDTH: f32 = 160.0;
const DEFAULT_MAX_AUTO_MENU_WIDTH: f32 = 360.0;
const DEFAULT_FALLBACK_MENU_WIDTH: f32 = 200.0;
const DEFAULT_MAX_MENU_HEIGHT_DESKTOP: f32 = 260.0;
const DEFAULT_MAX_MENU_HEIGHT_TOUCH: f32 = 320.0;
const COLOR_DOT_SIZE: f32 = 8.0;

pub type DropdownSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type DropdownClearCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub type DropdownOpenCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Single selectable row inside a [`Dropdown`] menu.
#[derive(Clone, Debug, PartialEq)]
pub struct DropdownOption {
    pub value: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub icon_variant: IconVariant,
    pub description: Option<SharedString>,
    pub trailing: Option<SharedString>,
    pub color_dot: Option<Color>,
    pub favorite: Option<bool>,
    pub disabled: bool,
    /// When set, the label is drawn in this face so a font list previews itself.
    pub preview_font: Option<SharedString>,
}

impl DropdownOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            icon_variant: IconVariant::Outline,
            description: None,
            trailing: None,
            color_dot: None,
            favorite: None,
            disabled: false,
            preview_font: None,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        self.icon_variant = variant;
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    pub fn color_dot(mut self, color: Color) -> Self {
        self.color_dot = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn favorite(mut self, is_favorite: bool) -> Self {
        self.favorite = Some(is_favorite);
        self
    }

    /// Draws the option label in `family`.
    pub fn preview_font(mut self, family: impl Into<SharedString>) -> Self {
        self.preview_font = Some(family.into());
        self
    }
}

/// Entry inside a [`Dropdown`] list: an option row, a hairline separator, or a group heading.
#[derive(Clone, Debug, PartialEq)]
pub enum DropdownItem {
    Option(DropdownOption),
    Separator,
    Group(SharedString),
}

impl DropdownItem {
    pub fn option(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self::Option(DropdownOption::new(value, label))
    }

    pub fn separator() -> Self {
        Self::Separator
    }

    pub fn group(title: impl Into<SharedString>) -> Self {
        Self::Group(title.into())
    }
}

impl From<DropdownOption> for DropdownItem {
    fn from(option: DropdownOption) -> Self {
        Self::Option(option)
    }
}

struct DropdownState {
    is_open: bool,
    was_open: bool,
    search_query: String,
    highlighted_idx: Option<usize>,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    fallback_focus: FocusHandle,
    search_focus: FocusHandle,
    scroll_handle: ScrollHandle,
}

impl DropdownState {
    fn new(cx: &mut App) -> Self {
        Self {
            is_open: false,
            was_open: false,
            search_query: String::new(),
            highlighted_idx: None,
            trigger_bounds: Rc::new(Cell::new(None)),
            fallback_focus: cx.focus_handle(),
            search_focus: cx.focus_handle(),
            scroll_handle: ScrollHandle::new(),
        }
    }
}

#[derive(Clone)]
struct SelectContext {
    state: gpui::Entity<DropdownState>,
    controlled_open: Option<bool>,
    trigger_focus: Option<FocusHandle>,
    on_select: Option<DropdownSelectCallback>,
    on_open_change: Option<DropdownOpenCallback>,
}

impl SelectContext {
    fn close(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            if self.controlled_open.is_none() {
                s.is_open = false;
            }
            s.search_query.clear();
            s.highlighted_idx = None;
            cx.notify();
        });
        if let Some(ref cb) = self.on_open_change {
            cb(false, window, cx);
        }
        if let Some(ref focus) = self.trigger_focus {
            window.focus(focus, cx);
        }
    }

    fn choose(&self, value: SharedString, window: &mut Window, cx: &mut App) {
        self.close(window, cx);
        if let Some(ref focus) = self.trigger_focus {
            window.focus(focus, cx);
        }
        if let Some(ref cb) = self.on_select {
            cb(value, window, cx);
        }
    }
}

/// Reusable dropdown select control (`Small` field trigger + `Large -> Medium -> Small` floating
/// anchored menu, DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct Dropdown {
    id: SharedString,
    items: Vec<DropdownItem>,
    selected: Option<SharedString>,
    placeholder: SharedString,
    label: Option<SharedString>,
    leading_icon: Option<SharedString>,
    width: Option<Pixels>,
    menu_width: Option<Pixels>,
    max_menu_height: Option<Pixels>,
    compact: bool,
    searchable: bool,
    search_placeholder: SharedString,
    empty_text: SharedString,
    clearable: bool,
    open: Option<bool>,
    disabled: bool,
    driven: bool,
    invalid: bool,
    force_state: Option<InteractionState>,
    focus_handle: Option<FocusHandle>,
    on_select: Option<DropdownSelectCallback>,
    on_clear: Option<DropdownClearCallback>,
    on_open_change: Option<DropdownOpenCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Dropdown {
    pub fn new(
        id: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected: Option<SharedString>,
    ) -> Self {
        Self::from_items(
            id,
            options.into_iter().map(DropdownItem::Option).collect(),
            selected,
        )
    }

    pub fn from_items(
        id: impl Into<SharedString>,
        items: Vec<DropdownItem>,
        selected: Option<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            selected,
            placeholder: "Select…".into(),
            label: None,
            leading_icon: None,
            width: None,
            menu_width: None,
            max_menu_height: None,
            compact: false,
            searchable: false,
            search_placeholder: "Search…".into(),
            empty_text: "No matching options".into(),
            clearable: false,
            open: None,
            disabled: false,
            driven: false,
            invalid: false,
            force_state: None,
            focus_handle: None,
            on_select: None,
            on_clear: None,
            on_open_change: None,
            theme: None,
            density: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.leading_icon = Some(name.into());
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn fill_width(mut self) -> Self {
        self.width = None;
        self
    }

    pub fn menu_width(mut self, w: Pixels) -> Self {
        self.menu_width = Some(w);
        self
    }

    pub fn max_menu_height(mut self, h: Pixels) -> Self {
        self.max_menu_height = Some(h);
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn compact_mode(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.search_placeholder = placeholder.into();
        self
    }

    pub fn empty_text(mut self, empty_text: impl Into<SharedString>) -> Self {
        self.empty_text = empty_text.into();
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn driven(mut self, driven: bool) -> Self {
        self.driven = driven;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_clear(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(cb));
        self
    }

    pub fn on_open_change(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Rc::new(cb));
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

/// Filters dropdown items by case-insensitive substring on label, value, or description,
/// pruning empty group headers and collapsing leading, trailing, or consecutive separators.
pub(crate) fn filter_dropdown_items(items: &[DropdownItem], query: &str) -> Vec<DropdownItem> {
    let q = query.trim().to_ascii_lowercase();
    let matches_option = |opt: &DropdownOption| -> bool {
        if q.is_empty() {
            return true;
        }
        opt.label.to_ascii_lowercase().contains(&q)
            || opt.value.to_ascii_lowercase().contains(&q)
            || opt
                .description
                .as_ref()
                .is_some_and(|d| d.to_ascii_lowercase().contains(&q))
    };

    let mut filtered = Vec::with_capacity(items.len());
    let mut pending_group: Option<SharedString> = None;
    let mut pending_separator = false;
    let mut emitted_option = false;

    for item in items {
        match item {
            DropdownItem::Group(title) => {
                pending_group = Some(title.clone());
            }
            DropdownItem::Separator => {
                if emitted_option {
                    pending_separator = true;
                }
            }
            DropdownItem::Option(opt) => {
                if !matches_option(opt) {
                    continue;
                }
                if pending_separator && emitted_option {
                    filtered.push(DropdownItem::Separator);
                }
                if let Some(title) = pending_group.take() {
                    filtered.push(DropdownItem::Group(title));
                }
                pending_separator = false;
                filtered.push(DropdownItem::Option(opt.clone()));
                emitted_option = true;
            }
        }
    }

    filtered
}

pub(crate) fn first_enabled_index(enabled: &[bool]) -> Option<usize> {
    enabled.iter().position(|&ok| ok)
}

pub(crate) fn last_enabled_index(enabled: &[bool]) -> Option<usize> {
    enabled.iter().rposition(|&ok| ok)
}

pub(crate) fn step_enabled_index(
    enabled: &[bool],
    current: Option<usize>,
    delta: isize,
) -> Option<usize> {
    let len = enabled.len();
    if len == 0 || !enabled.iter().any(|&ok| ok) {
        return None;
    }
    if delta == 0 {
        return current
            .filter(|&ix| enabled.get(ix).copied() == Some(true))
            .or_else(|| first_enabled_index(enabled));
    }

    let dir = if delta > 0 { 1isize } else { -1isize };
    let start = match current {
        Some(ix) if ix < len => ix as isize,
        _ => {
            return if dir > 0 {
                first_enabled_index(enabled)
            } else {
                last_enabled_index(enabled)
            };
        }
    };

    for step in 1..=len {
        let idx = (start + dir * step as isize).rem_euclid(len as isize) as usize;
        if enabled[idx] {
            return Some(idx);
        }
    }
    None
}

pub(crate) fn should_open_upward(
    trigger_bounds: Bounds<Pixels>,
    viewport_height: Pixels,
    estimated_menu_height: Pixels,
    margin: Pixels,
    gap: Pixels,
) -> bool {
    let space_below = viewport_height - trigger_bounds.bottom() - margin - gap;
    let space_above = trigger_bounds.top() - margin - gap;
    space_below < estimated_menu_height && space_above > space_below
}

fn initial_highlight_for_items(
    items: &[DropdownItem],
    selected: Option<&SharedString>,
) -> Option<usize> {
    let mut enabled = Vec::new();
    let mut selected_ix = None;
    for item in items {
        if let DropdownItem::Option(opt) = item {
            let ix = enabled.len();
            let is_enabled = !opt.disabled;
            enabled.push(is_enabled);
            if is_enabled && selected_ix.is_none() && selected.is_some_and(|s| s == &opt.value) {
                selected_ix = Some(ix);
            }
        }
    }
    selected_ix.or_else(|| first_enabled_index(&enabled))
}

fn estimate_menu_min_width(
    items: &[DropdownItem],
    sizes: &gpui_duckx_theme::ControlSizes,
    theme: &Theme,
) -> f32 {
    let scale = theme.ui_scale.max(0.5);
    let min_w = DEFAULT_MIN_MENU_WIDTH * scale;
    let max_w = DEFAULT_MAX_AUTO_MENU_WIDTH * scale;
    let gap = theme.frame.gap(FrameTier::Small);
    let chrome = 2.0 * theme.frame.padding(FrameTier::Large)
        + 2.0 * theme.frame.padding(FrameTier::Medium)
        + 2.0 * sizes.inset_x_compact
        + sizes.icon_xs
        + gap
        + 8.0;

    let mut max_row_w = min_w;
    for item in items {
        let DropdownItem::Option(opt) = item else {
            continue;
        };
        let label_w = opt.label.chars().count() as f32 * (theme.typography.md * 0.60);
        let desc_w = opt
            .description
            .as_ref()
            .map_or(0.0, |d| d.chars().count() as f32 * (theme.typography.xs * 0.56));
        let left_prefix = (if opt.color_dot.is_some() {
            COLOR_DOT_SIZE + gap
        } else {
            0.0
        }) + (if opt.icon.is_some() {
            sizes.icon_small + gap
        } else {
            0.0
        });
        let trailing_w = opt.trailing.as_ref().map_or(0.0, |t| {
            t.chars().count() as f32 * (theme.typography.xs * 0.64) + gap * 2.0
        });
        let row_w = chrome + left_prefix + label_w.max(desc_w) + trailing_w;
        if row_w > max_row_w {
            max_row_w = row_w;
        }
    }
    max_row_w.clamp(min_w, max_w)
}

fn estimate_menu_height(
    filtered_items: &[DropdownItem],
    row_h: f32,
    max_list_h: f32,
    searchable: bool,
    search_h: f32,
    theme: &Theme,
) -> Pixels {
    let med_pad = theme.frame.padding(FrameTier::Medium);
    let large_pad = theme.frame.padding(FrameTier::Large);
    let mut list_h = med_pad * 2.0;

    let count = filtered_items.len();
    if count == 0 {
        list_h += row_h;
    } else {
        for (ix, item) in filtered_items.iter().enumerate() {
            match item {
                DropdownItem::Group(_) => list_h += 22.0,
                DropdownItem::Separator => list_h += 1.0,
                DropdownItem::Option(opt) => {
                    list_h += row_h;
                    if opt.description.is_some() {
                        list_h += 16.0;
                    }
                }
            }
            if ix + 1 < count {
                list_h += med_pad;
            }
        }
    }

    let clamped_list_h = list_h.min(max_list_h);
    let search_block_h = if searchable {
        search_h + med_pad * 2.0 + 1.0 + large_pad * 2.0
    } else {
        0.0
    };
    px(clamped_list_h + search_block_h + large_pad * 2.0)
}

fn render_color_dot(color: Color, border: Color) -> impl IntoElement {
    div()
        .w(px(COLOR_DOT_SIZE))
        .h(px(COLOR_DOT_SIZE))
        .flex_shrink_0()
        .rounded_full()
        .bg(to_hsla(color))
        .border_1()
        .border_color(to_hsla(border))
}

struct TriggerNavInfo {
    enabled_flags: Vec<bool>,
    selectable_values: Vec<SharedString>,
    selectable_child_indices: Vec<usize>,
    state: gpui::Entity<DropdownState>,
}

fn choose_highlighted(
    state: &gpui::Entity<DropdownState>,
    enabled_flags: &[bool],
    selectable_values: &[SharedString],
    ctx: &SelectContext,
    window: &mut Window,
    cx: &mut App,
) {
    let idx = state
        .read(cx)
        .highlighted_idx
        .filter(|&i| enabled_flags.get(i).copied() == Some(true))
        .or_else(|| first_enabled_index(enabled_flags));
    if let Some(i) = idx
        && let Some(val) = selectable_values.get(i)
    {
        ctx.choose(val.clone(), window, cx);
    }
}

fn navigate_highlight(
    key: &str,
    searchable: bool,
    search_query_empty: bool,
    enabled_flags: &[bool],
    selectable_child_indices: &[usize],
    state: &gpui::Entity<DropdownState>,
    cx: &mut App,
) -> bool {
    let current = state.read(cx).highlighted_idx;
    let next = match key {
        "down" => step_enabled_index(enabled_flags, current, 1),
        "up" => step_enabled_index(enabled_flags, current, -1),
        "home" if !searchable || search_query_empty => first_enabled_index(enabled_flags),
        "end" if !searchable || search_query_empty => last_enabled_index(enabled_flags),
        _ => return false,
    };

    if let Some(target_ix) = next {
        state.update(cx, |s, cx| {
            s.highlighted_idx = Some(target_ix);
            if let Some(&child_ix) = selectable_child_indices.get(target_ix) {
                s.scroll_handle.scroll_to_item(child_ix);
            }
            cx.notify();
        });
    }
    true
}

impl RenderOnce for Dropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let is_forced_active = self.force_state == Some(InteractionState::Active);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        let state = self.force_state.is_none().then(|| {
            window.use_keyed_state(
                SharedString::from(format!("{}-dropdown-state", self.id)),
                cx,
                |_, cx| DropdownState::new(cx),
            )
        });

        let active_focus = self
            .focus_handle
            .or_else(|| state.as_ref().map(|st| st.read(cx).fallback_focus.clone()));
        let is_focused =
            active_focus.as_ref().is_some_and(|h| h.is_focused(window)) || is_forced_active;

        let controlled_open = self.open;
        let is_open = if interactive {
            controlled_open.unwrap_or_else(|| state.as_ref().is_some_and(|st| st.read(cx).is_open))
        } else {
            false
        };
        let presence = use_presence(
            SharedString::from(format!("{}-dd-presence", self.id)),
            is_open,
            motion_duration(&theme, MotionDuration::Fast),
            window,
            cx,
        );

        let just_opened = if let Some(ref st) = state {
            let prev_open = st.read(cx).was_open;
            if prev_open != is_open {
                let initial_hl = if is_open {
                    initial_highlight_for_items(&self.items, self.selected.as_ref())
                } else {
                    None
                };
                st.update(cx, |s, _| {
                    s.was_open = is_open;
                    s.search_query.clear();
                    s.highlighted_idx = initial_hl;
                    if !is_open && controlled_open.is_none() {
                        s.is_open = false;
                    }
                });
                if is_open && presence.is_visible() {
                    st.read(cx)
                        .scroll_handle
                        .set_offset(point(px(0.0), px(0.0)));
                    if self.searchable {
                        let search_focus = st.read(cx).search_focus.clone();
                        window.focus(&search_focus, cx);
                    }
                } else if !is_open
                    && self.searchable
                    && let Some(handle) = active_focus.as_ref()
                {
                    // Keep the exiting search field from holding focus after close.
                    let search_focus = st.read(cx).search_focus.clone();
                    if search_focus.is_focused(window) {
                        window.focus(handle, cx);
                    }
                }
                is_open
            } else {
                false
            }
        } else {
            false
        };

        let selected_opt = self.selected.as_ref().and_then(|sel| {
            self.items.iter().find_map(|item| match item {
                DropdownItem::Option(opt) if &opt.value == sel => Some(opt),
                _ => None,
            })
        });

        let trigger_h = if self.compact {
            sizes.field_row
        } else {
            sizes.input
        };
        let text_size = if self.compact {
            TextSize::Md
        } else {
            TextSize::Base
        };
        let show_active_chrome = is_open || is_focused;
        let small_r = px(theme.frame.radius(FrameTier::Small));

        let border = if is_driven {
            theme.node.driven_fg.opacity(0.6)
        } else if self.invalid {
            theme.status.error
        } else if show_active_chrome {
            theme.accent
        } else if is_hover {
            theme.button.border_hover
        } else {
            theme.field.border
        };

        let bg = if is_hover && !theme.appearance.is_dark() {
            theme.field.hover_bg
        } else if is_hover {
            theme.field.bg.mix(theme.field.hover_bg, 0.08)
        } else {
            theme.field.bg
        };

        let bounds_cell = state.as_ref().map(|st| st.read(cx).trigger_bounds.clone());

        let mut trigger = div()
            .id(SharedString::from(format!("{}-trigger", self.id)))
            .relative()
            .w_full()
            .h(px(trigger_h))
            .px(px(sizes.inset_x_compact))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .rounded(small_r)
            .bg(to_hsla(bg))
            .border_1()
            .border_color(to_hsla(border))
            .when(is_disabled, |d| d.opacity(0.42));

        if let Some(ref cell) = bounds_cell {
            let writer = cell.clone();
            let register_press = interactive;
            let tracker = canvas(
                move |bounds, window, cx| {
                    writer.set(Some(bounds));
                    if register_press {
                        remember_activatable_hitbox(bounds, window, cx);
                    }
                    bounds
                },
                |_, _, _, _| {},
            )
            .size_full();
            trigger = trigger.child(div().absolute().inset_0().child(tracker));
        }

        if let Some(ref lbl) = self.label {
            trigger = trigger.child(
                Text::new(lbl.clone())
                    .xs()
                    .muted()
                    .nowrap()
                    .theme(theme.clone()),
            );
        }

        if let Some(ref fixed_ic) = self.leading_icon {
            trigger = trigger.child(
                Icon::new(fixed_ic.clone())
                    .size(px(sizes.icon_small))
                    .color(if show_active_chrome {
                        theme.accent
                    } else {
                        theme.text.muted
                    })
                    .theme(theme.clone()),
            );
        } else if let Some(opt) = selected_opt {
            if let Some(dot) = opt.color_dot {
                trigger = trigger.child(render_color_dot(dot, theme.panel.bg));
            } else if let Some(ref opt_ic) = opt.icon {
                trigger = trigger.child(
                    Icon::new(opt_ic.clone())
                        .variant(opt.icon_variant)
                        .size(px(sizes.icon_small))
                        .color(if is_driven {
                            theme.node.driven_fg
                        } else {
                            theme.text.secondary
                        })
                        .theme(theme.clone()),
                );
            }
        }

        let display_text = selected_opt
            .map(|o| o.label.clone())
            .or_else(|| self.selected.clone());
        let value_el = if let Some(val_label) = display_text {
            Text::new(val_label)
                .size(text_size)
                .color(if is_driven {
                    theme.node.driven_fg
                } else {
                    theme.text.primary
                })
                .truncate()
                .theme(theme.clone())
        } else {
            Text::new(self.placeholder.clone())
                .size(text_size)
                .muted()
                .truncate()
                .theme(theme.clone())
        };

        trigger = trigger.child(div().flex_1().min_w_0().overflow_hidden().child(value_el));

        if self.clearable && self.selected.is_some() && interactive {
            let clear_side = if self.compact {
                sizes.icon + 2.0
            } else {
                sizes.field_row
            };
            let clear_hover_bg = to_hsla(theme.button_hover_bg());
            let on_clear = self.on_clear.clone();
            let clear_state = state.clone();
            trigger = trigger.child(
                div()
                    .id(SharedString::from(format!("{}-clear", self.id)))
                    .w(px(clear_side))
                    .h(px(clear_side))
                    .p(px(sizes.inset_icon_compact))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.frame.radius_min))
                    .cursor_pointer()
                    .hover(move |s| s.bg(clear_hover_bg))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        cx.stop_propagation();
                        if let Some(ref st) = clear_state {
                            st.update(cx, |s, _| s.highlighted_idx = None);
                        }
                        if let Some(ref cb) = on_clear {
                            cb(w, cx);
                        }
                    })
                    .child(
                        Icon::new("x")
                            .fill_height()
                            .color(theme.text.muted)
                            .theme(theme.clone()),
                    ),
            );
        }

        let trailing_icon = if is_driven {
            Icon::new("link")
                .size(px(sizes.icon_xs))
                .color(theme.node.driven_fg)
                .theme(theme.clone())
        } else {
            Icon::new(if show_active_chrome && (is_open || is_forced_active) {
                "chevron-up"
            } else {
                "chevron-down"
            })
            .size(px(sizes.icon_xs))
            .color(if show_active_chrome {
                theme.accent
            } else {
                theme.text.muted
            })
            .theme(theme.clone())
        };
        trigger = trigger.child(div().flex_shrink_0().child(trailing_icon));

        if interactive {
            let hover_border = to_hsla(theme.button.border_hover);
            trigger = trigger
                .cursor_pointer()
                .when(!show_active_chrome && !self.invalid, |d| {
                    d.hover(move |s| s.border_color(hover_border))
                });
        }

        let mut popover_el: Option<gpui::AnyElement> = None;

        // Build filtered items and selectable index mappings whenever interactive.
        let mut trigger_nav_info: Option<TriggerNavInfo> = None;

        if interactive && let Some(ref st) = state {
            let search_query = st.read(cx).search_query.clone();
            let filtered_items = if self.searchable {
                filter_dropdown_items(&self.items, &search_query)
            } else {
                self.items.clone()
            };

            let mut enabled_flags: Vec<bool> = Vec::new();
            let mut selectable_values: Vec<SharedString> = Vec::new();
            let mut selectable_child_indices: Vec<usize> = Vec::new();

            for item in &filtered_items {
                if let DropdownItem::Option(opt) = item {
                    enabled_flags.push(!opt.disabled);
                    selectable_values.push(opt.value.clone());
                }
            }

            if presence.is_visible() {
                let current_hl = st.read(cx).highlighted_idx;
                let valid_hl = current_hl
                    .filter(|&ix| enabled_flags.get(ix).copied() == Some(true))
                    .or_else(|| first_enabled_index(&enabled_flags));
                if valid_hl != current_hl {
                    st.update(cx, |s, _| s.highlighted_idx = valid_hl);
                }

                let scroll_handle = st.read(cx).scroll_handle.clone();
                let highlighted_idx = valid_hl;
                let row_h = if self.compact {
                    sizes.button_md
                } else {
                    sizes.list_row
                };
                let max_menu_h = self.max_menu_height.unwrap_or_else(|| {
                    px(match density {
                        Density::Desktop => DEFAULT_MAX_MENU_HEIGHT_DESKTOP,
                        Density::Touch => DEFAULT_MAX_MENU_HEIGHT_TOUCH,
                    })
                });
                let hover_bg = to_hsla(theme.button_hover_bg());
                let hover_border = to_hsla(theme.button.border_hover);
                let active_bg = to_hsla(theme.button_active_bg());
                let active_border = to_hsla(theme.button.border_active);
                let med_pad = theme.frame.padding(FrameTier::Medium);

                let select_ctx = SelectContext {
                    state: st.clone(),
                    controlled_open,
                    trigger_focus: active_focus.clone(),
                    on_select: self.on_select.clone(),
                    on_open_change: self.on_open_change.clone(),
                };

                let mut list_container = div()
                    .id(SharedString::from(format!("{}-list", self.id)))
                    .w_full()
                    .rounded(px(theme.frame.radius(FrameTier::Medium)))
                    .p(px(med_pad))
                    .flex()
                    .flex_col()
                    .gap(px(theme.frame.gap(FrameTier::Medium)))
                    .max_h(max_menu_h)
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    // Scroll first (GPUI runs listeners in reverse registration order), then stop propagation so the canvas behind doesn't zoom.
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation());

                let mut direct_child_ix = 0usize;
                let mut opt_ix = 0usize;

                if selectable_values.is_empty() {
                    list_container = list_container.child(
                        div()
                            .w_full()
                            .py(px(sizes.inset_x_compact))
                            .px(px(sizes.inset_x_compact))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Text::new(self.empty_text.clone())
                                    .sm()
                                    .muted()
                                    .theme(theme.clone()),
                            ),
                    );
                } else {
                    let edge_opacity = crate::scroll_edge_fade::ScrollEdgeOpacity::vertical(
                        &scroll_handle,
                        &theme,
                        crate::panel::SurfaceKind::Floating,
                    );
                    for item in &filtered_items {
                        match item {
                            DropdownItem::Group(title) => {
                                let child_ix = direct_child_ix;
                                let item_op = edge_opacity.item_opacity(&scroll_handle, child_ix);
                                let mut grp = div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .px(px(sizes.inset_x_compact))
                                    .pt(px(theme.frame.radius_min))
                                    .child(
                                        Text::new(title.clone())
                                            .xs()
                                            .semibold()
                                            .muted()
                                            .truncate()
                                            .theme(theme.clone()),
                                    );
                                if item_op < 0.999 {
                                    grp = grp.opacity(item_op);
                                }
                                list_container = list_container.child(grp);
                                direct_child_ix += 1;
                            }
                            DropdownItem::Separator => {
                                let child_ix = direct_child_ix;
                                let item_op = edge_opacity.item_opacity(&scroll_handle, child_ix);
                                let mut sep = div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .child(Divider::horizontal().theme(theme.clone()));
                                if item_op < 0.999 {
                                    sep = sep.opacity(item_op);
                                }
                                list_container = list_container.child(sep);
                                direct_child_ix += 1;
                            }
                            DropdownItem::Option(opt) => {
                                let this_opt_ix = opt_ix;
                                opt_ix += 1;
                                let child_ix = direct_child_ix;
                                let item_op = edge_opacity.item_opacity(&scroll_handle, child_ix);
                                selectable_child_indices.push(direct_child_ix);
                                direct_child_ix += 1;

                                let is_selected =
                                    self.selected.as_ref().is_some_and(|sel| sel == &opt.value);
                                let is_highlighted = highlighted_idx == Some(this_opt_ix);
                                let row_value = opt.value.clone();
                                let row_ctx = select_ctx.clone();
                                let hover_st = st.clone();

                                let mut left_info = div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .when(opt.description.is_some(), |d| {
                                        d.gap(px(theme.frame.radius_min))
                                    })
                                    .child({
                                        let mut label = Text::new(opt.label.clone())
                                            .md()
                                            .color(if is_selected {
                                                theme.button.active_fg
                                            } else {
                                                theme.text.primary
                                            })
                                            .truncate()
                                            .theme(theme.clone());
                                        if let Some(family) = opt.preview_font.clone() {
                                            label = label.font_family(family);
                                        }
                                        label
                                    });
                                if let Some(ref desc) = opt.description {
                                    left_info = left_info.child(
                                        Text::new(desc.clone())
                                            .xs()
                                            .muted()
                                            .truncate()
                                            .theme(theme.clone()),
                                    );
                                }

                                let mut left = div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(theme.frame.gap(FrameTier::Small)));

                                if let Some(dot) = opt.color_dot {
                                    left = left.child(render_color_dot(dot, theme.panel.bg));
                                }
                                if let Some(ref ic) = opt.icon {
                                    left = left.child(
                                        Icon::new(ic.clone())
                                            .variant(opt.icon_variant)
                                            .size(px(sizes.icon_small))
                                            .color(if is_selected {
                                                theme.accent
                                            } else {
                                                theme.text.secondary
                                            })
                                            .theme(theme.clone()),
                                    );
                                }
                                left = left.child(left_info);

                                let mut right = Row::new()
                                    .gap_small()
                                    .theme(theme.clone())
                                    .when_some(opt.trailing.clone(), |r, t| {
                                        r.child(
                                            Text::new(t)
                                                .xs()
                                                .mono()
                                                .muted()
                                                .nowrap()
                                                .theme(theme.clone()),
                                        )
                                    });
                                if is_selected {
                                    right = right.child(
                                        Icon::new("check")
                                            .size(px(sizes.icon_xs))
                                            .color(theme.accent)
                                            .theme(theme.clone()),
                                    );
                                }

                                let row = div()
                                    .id(SharedString::from(format!(
                                        "{}-opt-{this_opt_ix}-{}",
                                        self.id, opt.value
                                    )))
                                    .w_full()
                                    .flex_shrink_0()
                                    .min_h(px(row_h))
                                    .px(px(sizes.inset_x_compact))
                                    .when(opt.description.is_some(), |d| {
                                        d.py(
                                            px(theme.frame.medium.padding + theme.frame.radius_min),
                                        )
                                    })
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(theme.frame.gap(FrameTier::Small)))
                                    .rounded(small_r)
                                    .border_1()
                                    .border_color(if is_selected {
                                        active_border
                                    } else {
                                        transparent_hsla()
                                    })
                                    .when(is_selected, |d| d.bg(active_bg))
                                    .when(is_highlighted && !is_selected, |d| {
                                        d.bg(hover_bg).border_color(hover_border)
                                    })
                                    .when_some(
                                        {
                                            let op = if opt.disabled {
                                                0.42 * item_op
                                            } else {
                                                item_op
                                            };
                                            (op < 0.999).then_some(op)
                                        },
                                        |d, op| d.opacity(op),
                                    )
                                    .when(!opt.disabled, |d| {
                                        let border = if is_selected {
                                            active_border
                                        } else {
                                            hover_border
                                        };
                                        d.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg).border_color(border))
                                            .on_mouse_move(move |_, _, cx| {
                                                if hover_st.read(cx).highlighted_idx
                                                    != Some(this_opt_ix)
                                                {
                                                    hover_st.update(cx, |s, cx| {
                                                        s.highlighted_idx = Some(this_opt_ix);
                                                        cx.notify();
                                                    });
                                                }
                                            })
                                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                                cx.stop_propagation();
                                                row_ctx.choose(row_value.clone(), w, cx);
                                            })
                                    })
                                    .child(left)
                                    .child(div().flex_shrink_0().child(right));

                                list_container = list_container.child(row);
                            }
                        }
                    }
                }

                if just_opened
                    && let Some(hl) = valid_hl
                    && let Some(&child_ix) = selectable_child_indices.get(hl)
                {
                    scroll_handle.scroll_to_item(child_ix);
                }

                let resolved_menu_w = self.menu_width.unwrap_or_else(|| {
                    let measured = bounds_cell
                        .as_ref()
                        .and_then(|c| c.get())
                        .map(|b| b.size.width.as_f32())
                        .or_else(|| self.width.map(|w| w.as_f32()))
                        .unwrap_or(DEFAULT_FALLBACK_MENU_WIDTH);
                    let content_min_w = estimate_menu_min_width(&filtered_items, &sizes, &theme);
                    let vp_max = (window.viewport_size().width.as_f32() - layout::CHROME_GAP * 2.0)
                        .max(DEFAULT_MIN_MENU_WIDTH);
                    px(measured.max(content_min_w).min(vp_max))
                });

                let mut panel = Frame::floating()
                    .width(resolved_menu_w)
                    .theme(theme.clone())
                    .density(density);

                if self.searchable {
                    let search_focus = st.read(cx).search_focus.clone();
                    let st_change = st.clone();
                    let search_items = self.items.clone();
                    let ctx_submit = select_ctx.clone();
                    let ctx_escape = select_ctx.clone();
                    let st_submit = st.clone();
                    let values_submit = selectable_values.clone();
                    let enabled_submit = enabled_flags.clone();
                    let trigger_focus_esc = active_focus.clone();

                    let search_input = TextInput::new(
                        SharedString::from(format!("{}-search", self.id)),
                        search_query.clone(),
                    )
                    .compact()
                    .icon("search")
                    .placeholder(self.search_placeholder.clone())
                    .clearable(true)
                    .focus_handle(search_focus)
                    .on_change(move |next_q, _, cx| {
                        let next_filtered = filter_dropdown_items(&search_items, &next_q);
                        let next_enabled: Vec<bool> = next_filtered
                            .iter()
                            .filter_map(|it| match it {
                                DropdownItem::Option(o) => Some(!o.disabled),
                                _ => None,
                            })
                            .collect();
                        let next_hl = first_enabled_index(&next_enabled);
                        st_change.update(cx, |s, cx| {
                            s.search_query = next_q;
                            s.highlighted_idx = next_hl;
                            s.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                            if next_hl.is_some() {
                                // First matching option may sit below a group header; reset scroll to top cleanly.
                                s.scroll_handle.scroll_to_item(0);
                            }
                            cx.notify();
                        });
                    })
                    .on_submit(move |_, w, cx| {
                        choose_highlighted(
                            &st_submit,
                            &enabled_submit,
                            &values_submit,
                            &ctx_submit,
                            w,
                            cx,
                        );
                    })
                    .on_escape(move |w, cx| {
                        ctx_escape.close(w, cx);
                        if let Some(ref tf) = trigger_focus_esc {
                            w.focus(tf, cx);
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                    panel = panel
                        .child(
                            Frame::medium()
                                .transparent()
                                .fill_width()
                                .theme(theme.clone())
                                .density(density)
                                .child(search_input),
                        )
                        .child(Divider::horizontal().theme(theme.clone()));
                }

                let list_wrap = div()
                    .relative()
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(theme.frame.radius(FrameTier::Medium)))
                    .child(list_container)
                    .child(
                        crate::scroll_edge_fade::ScrollEdgeFade::vertical(&scroll_handle)
                            .surface(crate::panel::SurfaceKind::Floating)
                            .frame_tier(FrameTier::Medium)
                            .theme(theme.clone())
                            .density(density),
                    );
                panel = panel.child(list_wrap);

                let ctx_out = select_ctx.clone();
                let bounds_out = bounds_cell.clone();
                let search_focus_down = st.read(cx).search_focus.clone();
                let is_searchable = self.searchable;

                let st_key = st.clone();
                let enabled_key = enabled_flags.clone();
                let child_ix_key = selectable_child_indices.clone();
                let values_key = selectable_values.clone();
                let ctx_key = select_ctx.clone();
                let trigger_focus_esc = active_focus.clone();
                let query_empty = search_query.is_empty();

                let mut popover_wrapper = div().relative();
                if presence.is_entering() {
                    popover_wrapper = popover_wrapper
                        .occlude()
                        .child(
                            canvas(
                                |bounds, window, cx| {
                                    remember_activatable_hitbox(bounds, window, cx);
                                    bounds
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            if is_searchable {
                                w.focus(&search_focus_down, cx);
                            }
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down_out(move |ev, w, cx| {
                            if bounds_out
                                .as_ref()
                                .and_then(|c| c.get())
                                .is_some_and(|b| b.contains(&ev.position))
                            {
                                return;
                            }
                            // A left press on another activatable control is delivered.
                            // A press on empty canvas is consumed so it does not also select.
                            stop_outside_press(ev.button, true, w, cx);
                            ctx_out.close(w, cx);
                        })
                        .on_key_down(move |ev: &KeyDownEvent, w, cx| {
                            let key = ev.keystroke.key.as_str();
                            if navigate_highlight(
                                key,
                                is_searchable,
                                query_empty,
                                &enabled_key,
                                &child_ix_key,
                                &st_key,
                                cx,
                            ) {
                                cx.stop_propagation();
                                return;
                            }
                            if key == "enter" {
                                cx.stop_propagation();
                                choose_highlighted(
                                    &st_key,
                                    &enabled_key,
                                    &values_key,
                                    &ctx_key,
                                    w,
                                    cx,
                                );
                                return;
                            }
                            if key == "escape" {
                                cx.stop_propagation();
                                ctx_key.close(w, cx);
                                if let Some(ref tf) = trigger_focus_esc {
                                    w.focus(tf, cx);
                                }
                            }
                        });
                }
                let est_h = estimate_menu_height(
                    &filtered_items,
                    row_h,
                    max_menu_h.as_f32(),
                    self.searchable,
                    sizes.field_row,
                    &theme,
                );
                let gap = px(theme.frame.medium.padding);
                let margin = px(layout::CHROME_GAP);
                let open_upward = bounds_cell
                    .as_ref()
                    .and_then(|c| c.get())
                    .is_some_and(|tb| {
                        should_open_upward(tb, window.viewport_size().height, est_h, margin, gap)
                    });
                let slide = if open_upward {
                    SlideDirection::Up
                } else {
                    SlideDirection::Down
                };
                popover_wrapper = popover_wrapper.child(with_presence_motion(
                    panel,
                    SharedString::from(format!("{}-dropdown-motion", self.id)),
                    presence,
                    &theme,
                    MotionDuration::Base,
                    MotionDuration::Fast,
                    slide,
                ));

                let anchor_el = if let Some(tb) = bounds_cell.as_ref().and_then(|c| c.get()) {
                    if open_upward {
                        anchored()
                            .anchor(Anchor::BottomLeft)
                            .position(point(tb.left(), tb.top() - gap))
                    } else {
                        anchored()
                            .anchor(Anchor::TopLeft)
                            .position(point(tb.left(), tb.bottom() + gap))
                    }
                } else {
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.0), px(trigger_h + theme.frame.medium.padding)))
                };

                popover_el = Some(
                    deferred(
                        anchor_el
                            .snap_to_window_with_margin(margin)
                            .child(popover_wrapper),
                    )
                    .with_priority(3)
                    .into_any_element(),
                );
            }

            trigger_nav_info = Some(TriggerNavInfo {
                enabled_flags,
                selectable_values,
                selectable_child_indices,
                state: st.clone(),
            });
        }

        if interactive && let Some(handle) = active_focus {
            let click_focus = handle.clone();
            let click_state = state.clone();
            let click_on_open = self.on_open_change.clone();
            let click_searchable = self.searchable;

            trigger =
                trigger
                    .track_focus(&handle)
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        cx.stop_propagation();
                        let next_open = !is_open;
                        if let Some(ref st) = click_state {
                            st.update(cx, |s, cx| {
                                if controlled_open.is_none() {
                                    s.is_open = next_open;
                                }
                                cx.notify();
                            });
                            if next_open && click_searchable {
                                let sf = st.read(cx).search_focus.clone();
                                w.focus(&sf, cx);
                            } else {
                                w.focus(&click_focus, cx);
                            }
                        } else {
                            w.focus(&click_focus, cx);
                        }
                        if let Some(ref cb) = click_on_open {
                            cb(next_open, w, cx);
                        }
                    });

            if let Some(TriggerNavInfo {
                enabled_flags,
                selectable_values,
                selectable_child_indices,
                state: st,
            }) = trigger_nav_info
            {
                let key_on_open = self.on_open_change;
                let key_on_select = self.on_select;
                let key_searchable = self.searchable;
                let key_trigger_focus = handle.clone();

                trigger = trigger.on_key_down(move |ev: &KeyDownEvent, w, cx| {
                    let key = ev.keystroke.key.as_str();
                    let is_space = key == "space" || ev.keystroke.key_char.as_deref() == Some(" ");

                    if !is_open {
                        if matches!(key, "enter" | "up" | "down") || is_space {
                            cx.stop_propagation();
                            st.update(cx, |s, cx| {
                                if controlled_open.is_none() {
                                    s.is_open = true;
                                }
                                cx.notify();
                            });
                            if key_searchable {
                                let sf = st.read(cx).search_focus.clone();
                                w.focus(&sf, cx);
                            }
                            if let Some(ref cb) = key_on_open {
                                cb(true, w, cx);
                            }
                        }
                        return;
                    }

                    let query_empty = st.read(cx).search_query.is_empty();
                    if navigate_highlight(
                        key,
                        key_searchable,
                        query_empty,
                        &enabled_flags,
                        &selectable_child_indices,
                        &st,
                        cx,
                    ) {
                        cx.stop_propagation();
                        return;
                    }

                    let ctx = SelectContext {
                        state: st.clone(),
                        controlled_open,
                        trigger_focus: Some(key_trigger_focus.clone()),
                        on_select: key_on_select.clone(),
                        on_open_change: key_on_open.clone(),
                    };

                    if key == "enter" {
                        cx.stop_propagation();
                        choose_highlighted(&st, &enabled_flags, &selectable_values, &ctx, w, cx);
                        return;
                    }

                    if key == "escape" {
                        cx.stop_propagation();
                        ctx.close(w, cx);
                    }
                });
            }
        }

        let mut root = div().relative();
        root = match self.width {
            Some(w) => root.w(w).flex_shrink_0(),
            None => root.w_full(),
        };
        root = root.child(trigger);
        if let Some(pop) = popover_el {
            root = root.child(pop);
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};
    use gpui_duckx_theme::Color;

    use super::{
        Dropdown, DropdownItem, DropdownOption, filter_dropdown_items, first_enabled_index,
        initial_highlight_for_items, last_enabled_index, should_open_upward, step_enabled_index,
    };

    #[test]
    fn dropdown_builders_and_defaults() {
        let opts = vec![
            DropdownOption::new("normal", "Normal").icon("circle"),
            DropdownOption::new("multiply", "Multiply")
                .description("Multiplies colors")
                .trailing("M")
                .color_dot(Color::hex(0xf7995e))
                .disabled(true),
        ];
        let dd = Dropdown::new("blend", opts.clone(), Some("normal".into()))
            .placeholder("Blend…")
            .label("Mode")
            .width(px(220.0))
            .menu_width(px(260.0))
            .max_menu_height(px(240.0))
            .compact()
            .searchable(true)
            .clearable(true)
            .open(true);

        assert_eq!(dd.items.len(), 2);
        assert_eq!(dd.selected.as_deref(), Some("normal"));
        assert_eq!(dd.placeholder.as_ref(), "Blend…");
        assert_eq!(dd.label.as_deref(), Some("Mode"));
        assert_eq!(dd.width, Some(px(220.0)));
        assert_eq!(dd.menu_width, Some(px(260.0)));
        assert_eq!(dd.max_menu_height, Some(px(240.0)));
        assert!(dd.compact);
        assert!(dd.searchable);
        assert!(dd.clearable);
        assert_eq!(dd.open, Some(true));
        assert!(opts[1].disabled);
        assert!(opts[0].preview_font.is_none());
        let previewed = DropdownOption::new("arial", "Arial").preview_font("Arial");
        assert_eq!(previewed.preview_font.as_deref(), Some("Arial"));
    }

    #[test]
    fn filter_prunes_empty_groups_and_collapses_separators() {
        let items = vec![
            DropdownItem::separator(),
            DropdownItem::group("Local"),
            DropdownItem::Option(
                DropdownOption::new("ollama", "Ollama").description("Local inference"),
            ),
            DropdownItem::separator(),
            DropdownItem::group("Cloud"),
            DropdownItem::Option(
                DropdownOption::new("claude", "Claude Sonnet").description("Anthropic API"),
            ),
            DropdownItem::Option(
                DropdownOption::new("gemini", "Gemini Pro").description("Google AI"),
            ),
            DropdownItem::separator(),
        ];

        // Empty query keeps groups and removes leading/trailing separators
        let all = filter_dropdown_items(&items, "");
        assert_eq!(
            all,
            vec![
                DropdownItem::group("Local"),
                DropdownItem::option("ollama", "Ollama").into_option_with_desc("Local inference"),
                DropdownItem::separator(),
                DropdownItem::group("Cloud"),
                DropdownItem::option("claude", "Claude Sonnet")
                    .into_option_with_desc("Anthropic API"),
                DropdownItem::option("gemini", "Gemini Pro").into_option_with_desc("Google AI"),
            ]
        );

        // Query matching only Cloud item prunes "Local" group and stray separator
        let cloud_only = filter_dropdown_items(&items, "anthropic");
        assert_eq!(
            cloud_only,
            vec![
                DropdownItem::group("Cloud"),
                DropdownItem::option("claude", "Claude Sonnet")
                    .into_option_with_desc("Anthropic API"),
            ]
        );

        // Non-matching query yields empty vec
        assert!(filter_dropdown_items(&items, "nonexistent").is_empty());
    }

    trait OptionTestExt {
        fn into_option_with_desc(self, desc: &str) -> Self;
    }

    impl OptionTestExt for DropdownItem {
        fn into_option_with_desc(mut self, desc: &str) -> Self {
            if let DropdownItem::Option(ref mut o) = self {
                o.description = Some(desc.to_string().into());
            }
            self
        }
    }

    #[test]
    fn step_enabled_index_skips_disabled_and_wraps() {
        let flags = [false, true, false, true, false];
        assert_eq!(first_enabled_index(&flags), Some(1));
        assert_eq!(last_enabled_index(&flags), Some(3));
        assert_eq!(step_enabled_index(&flags, None, 1), Some(1));
        assert_eq!(step_enabled_index(&flags, None, -1), Some(3));
        assert_eq!(step_enabled_index(&flags, Some(1), 1), Some(3));
        assert_eq!(step_enabled_index(&flags, Some(3), 1), Some(1));
        assert_eq!(step_enabled_index(&flags, Some(1), -1), Some(3));
        assert_eq!(step_enabled_index(&[false, false], None, 1), None);
    }

    #[test]
    fn initial_highlight_prefers_selected_enabled_option() {
        let items = vec![
            DropdownItem::Option(DropdownOption::new("a", "A").disabled(true)),
            DropdownItem::Option(DropdownOption::new("b", "B")),
            DropdownItem::Option(DropdownOption::new("c", "C")),
        ];
        assert_eq!(
            initial_highlight_for_items(&items, Some(&"c".into())),
            Some(2)
        );
        // Disabled selected falls back to first enabled
        assert_eq!(
            initial_highlight_for_items(&items, Some(&"a".into())),
            Some(1)
        );
        assert_eq!(initial_highlight_for_items(&items, None), Some(1));
    }

    #[test]
    fn upward_flip_triggers_when_bottom_space_insufficient_and_top_is_larger() {
        let tb_bottom = Bounds::new(point(px(20.0), px(680.0)), size(px(200.0), px(30.0)));
        assert!(should_open_upward(
            tb_bottom,
            px(760.0),
            px(240.0),
            px(5.0),
            px(4.0)
        ));

        let tb_top = Bounds::new(point(px(20.0), px(40.0)), size(px(200.0), px(30.0)));
        assert!(!should_open_upward(
            tb_top,
            px(760.0),
            px(240.0),
            px(5.0),
            px(4.0)
        ));
    }

    #[test]
    fn estimate_menu_min_width_expands_for_long_model_labels_and_clamps() {
        use super::{
            DEFAULT_MAX_AUTO_MENU_WIDTH, DEFAULT_MIN_MENU_WIDTH, Density, Theme,
            estimate_menu_min_width,
        };
        let theme = Theme::duckx_dark();
        let sizes = theme.control_sizes(Density::Desktop);

        let short_items = vec![DropdownItem::Option(DropdownOption::new("a", "A"))];
        assert_eq!(
            estimate_menu_min_width(&short_items, &sizes, &theme),
            DEFAULT_MIN_MENU_WIDTH
        );

        let model_items = vec![DropdownItem::Option(
            DropdownOption::new("lotus-depth-d-v1-1.safetensors", "lotus-depth-d-v1-1")
                .description("1.6 GB")
                .trailing("SAFETENSORS"),
        )];
        let w = estimate_menu_min_width(&model_items, &sizes, &theme);
        assert!(w > 220.0, "expected widened menu width for model row, got {w}");
        assert!(w <= DEFAULT_MAX_AUTO_MENU_WIDTH);

        let huge_label = "a".repeat(200);
        let huge_items = vec![DropdownItem::Option(DropdownOption::new("x", huge_label))];
        assert_eq!(
            estimate_menu_min_width(&huge_items, &sizes, &theme),
            DEFAULT_MAX_AUTO_MENU_WIDTH
        );
    }
}
