//! Combobox: an editable search field plus a filtered option list
//! (`Large -> Medium -> Small`, DESIGN.md §3, §9.1).
//!
//! Field mode keeps the [`TextInput`] as the query and anchors the list under it.
//! [`Combobox::expanded`] draws the field and the list together in one floating island,
//! which is the canvas "search, place, then pick a socket" panel.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Bounds, FocusHandle, Hsla, IntoElement, KeyDownEvent,
    ListSizingBehavior, MouseButton, MouseDownEvent, ParentElement, Pixels, RenderOnce,
    ScrollStrategy, SharedString, Styled, UniformListScrollHandle, Window, anchored, canvas,
    deferred, div, point, px, uniform_list,
};
use gpui_duckx_theme::{ControlSizes, Density, FrameTier, MotionDuration, Theme, layout};

use crate::activatable_press::{remember_activatable_hitbox, stop_outside_press};
use crate::dropdown::{
    DropdownItem, DropdownOption, filter_dropdown_items, first_enabled_index, last_enabled_index,
    should_open_upward, step_enabled_index,
};
use crate::icon::{Icon, IconVariant};
use crate::inputs::TextInput;
use crate::layout::Divider;
use crate::motion::{
    PresencePhase, SlideDirection, motion_duration, use_presence, with_presence_motion,
};
use crate::panel::{Frame, SurfaceKind};
use crate::scroll_edge_fade::{ScrollEdgeFade, ScrollEdgeOpacity};
use crate::text::Text;
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla, transparent_hsla};

const DEFAULT_MENU_WIDTH: f32 = 240.0;
const DEFAULT_MAX_MENU_HEIGHT_DESKTOP: f32 = 260.0;
const DEFAULT_MAX_MENU_HEIGHT_TOUCH: f32 = 320.0;

pub type ComboboxSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type ComboboxCancelCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub type ComboboxOpenCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type ComboboxFavoriteCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type ComboboxDynamicItemsCallback = Rc<dyn Fn(&str) -> Vec<DropdownItem>>;

struct ComboboxState {
    open: bool,
    query: String,
    highlighted_idx: Option<usize>,
    focused_once: bool,
    focus: FocusHandle,
    scroll_handle: UniformListScrollHandle,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl ComboboxState {
    fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            query: String::new(),
            highlighted_idx: None,
            focused_once: false,
            focus: cx.focus_handle(),
            scroll_handle: UniformListScrollHandle::new(),
            trigger_bounds: Rc::new(Cell::new(None)),
        }
    }
}

/// Editable search field with a filtered suggestion list.
#[derive(IntoElement)]
pub struct Combobox {
    id: SharedString,
    items: Vec<DropdownItem>,
    selected: Option<SharedString>,
    placeholder: SharedString,
    empty_text: SharedString,
    width: Option<Pixels>,
    max_menu_height: Option<Pixels>,
    expanded: bool,
    autofocus: bool,
    compact: bool,
    disabled: bool,
    driven: bool,
    invalid: bool,
    force_state: Option<InteractionState>,
    on_select: Option<ComboboxSelectCallback>,
    on_cancel: Option<ComboboxCancelCallback>,
    on_open_change: Option<ComboboxOpenCallback>,
    on_toggle_favorite: Option<ComboboxFavoriteCallback>,
    dynamic_items: Option<ComboboxDynamicItemsCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Combobox {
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
            placeholder: "Search…".into(),
            empty_text: "No matching options".into(),
            width: None,
            max_menu_height: None,
            expanded: false,
            autofocus: false,
            compact: false,
            disabled: false,
            driven: false,
            invalid: false,
            force_state: None,
            on_select: None,
            on_cancel: None,
            on_open_change: None,
            on_toggle_favorite: None,
            dynamic_items: None,
            theme: None,
            density: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn empty_text(mut self, empty_text: impl Into<SharedString>) -> Self {
        self.empty_text = empty_text.into();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn max_menu_height(mut self, height: Pixels) -> Self {
        self.max_menu_height = Some(height);
        self
    }

    /// Draws the field and the list in one floating island instead of an anchored popup.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Focuses the search field the first time this combobox is painted.
    pub fn autofocus(mut self, autofocus: bool) -> Self {
        self.autofocus = autofocus;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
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

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_cancel(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(cb));
        self
    }

    pub fn on_open_change(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_favorite(
        mut self,
        cb: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_favorite = Some(Rc::new(cb));
        self
    }

    /// Produces query-dependent items prepended before static filtered items.
    pub fn dynamic_items(mut self, cb: impl Fn(&str) -> Vec<DropdownItem> + 'static) -> Self {
        self.dynamic_items = Some(Rc::new(cb));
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

#[derive(Clone, Copy)]
struct ListChrome {
    row_h: f32,
    max_menu_h: Pixels,
    small_r: Pixels,
    med_pad: f32,
    hover_bg: Hsla,
    hover_border: Hsla,
    active_bg: Hsla,
    active_border: Hsla,
}

fn resolve_combobox_items(
    items: &[DropdownItem],
    dynamic_items: Option<&ComboboxDynamicItemsCallback>,
    query: &str,
) -> Vec<DropdownItem> {
    let mut out = dynamic_items
        .filter(|_| !query.trim().is_empty())
        .map(|cb| cb(query))
        .unwrap_or_default();
    out.extend(filter_dropdown_items(items, query));
    out
}

fn option_label(items: &[DropdownItem], value: &SharedString) -> Option<SharedString> {
    items.iter().find_map(|item| match item {
        DropdownItem::Option(opt) if &opt.value == value => Some(opt.label.clone()),
        _ => None,
    })
}

fn enabled_flags(items: &[DropdownItem]) -> Vec<bool> {
    items
        .iter()
        .filter_map(|item| match item {
            DropdownItem::Option(opt) => Some(!opt.disabled),
            _ => None,
        })
        .collect()
}

fn selectable_values(items: &[DropdownItem]) -> Vec<SharedString> {
    items
        .iter()
        .filter_map(|item| match item {
            DropdownItem::Option(opt) => Some(opt.value.clone()),
            _ => None,
        })
        .collect()
}

struct ComboboxChooseCtx<'a> {
    flags: &'a [bool],
    values: &'a [SharedString],
    expanded: bool,
    on_select: Option<ComboboxSelectCallback>,
    on_open: Option<ComboboxOpenCallback>,
}

fn choose(
    state: &gpui::Entity<ComboboxState>,
    ctx: &ComboboxChooseCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) {
    let idx = state
        .read(cx)
        .highlighted_idx
        .filter(|&ix| ctx.flags.get(ix).copied() == Some(true))
        .or_else(|| first_enabled_index(ctx.flags));
    let Some(value) = idx.and_then(|ix| ctx.values.get(ix).cloned()) else {
        return;
    };
    if let Some(cb) = &ctx.on_select {
        cb(value, window, cx);
    }
    if !ctx.expanded {
        state.update(cx, |s, cx| {
            s.open = false;
            s.query.clear();
            s.highlighted_idx = None;
            cx.notify();
        });
        if let Some(cb) = &ctx.on_open {
            cb(false, window, cx);
        }
    }
}

#[derive(Clone)]
enum FlatRow {
    Group(SharedString),
    Separator,
    Option { opt_ix: usize, opt: DropdownOption },
}

fn flatten_rows(items: &[DropdownItem]) -> (Arc<[FlatRow]>, Vec<usize>, bool) {
    let mut rows = Vec::with_capacity(items.len());
    let mut child_indices = Vec::new();
    let mut opt_ix = 0usize;
    let mut has_descriptions = false;
    for item in items {
        match item {
            DropdownItem::Group(title) => rows.push(FlatRow::Group(title.clone())),
            DropdownItem::Separator => rows.push(FlatRow::Separator),
            DropdownItem::Option(opt) => {
                if opt.description.is_some() {
                    has_descriptions = true;
                }
                child_indices.push(rows.len());
                rows.push(FlatRow::Option {
                    opt_ix,
                    opt: opt.clone(),
                });
                opt_ix += 1;
            }
        }
    }
    (Arc::from(rows), child_indices, has_descriptions)
}

fn navigate(
    key: &str,
    query_empty: bool,
    flags: &[bool],
    child_indices: &[usize],
    state: &gpui::Entity<ComboboxState>,
    cx: &mut App,
) -> bool {
    let current = state.read(cx).highlighted_idx;
    let next = match key {
        "down" => step_enabled_index(flags, current, 1),
        "up" => step_enabled_index(flags, current, -1),
        "home" if query_empty => first_enabled_index(flags),
        "end" if query_empty => last_enabled_index(flags),
        _ => return false,
    };
    if let Some(ix) = next {
        state.update(cx, |s, cx| {
            s.highlighted_idx = Some(ix);
            if let Some(&child) = child_indices.get(ix) {
                s.scroll_handle
                    .scroll_to_item(child, ScrollStrategy::Nearest);
            }
            cx.notify();
        });
    }
    true
}

struct ComboboxListCtx<'a> {
    rows: Arc<[FlatRow]>,
    has_descriptions: bool,
    flags: &'a [bool],
    values: &'a [SharedString],
    highlighted: Option<usize>,
    state: Option<gpui::Entity<ComboboxState>>,
    scroll: UniformListScrollHandle,
    chrome: &'a ListChrome,
}

fn render_list(
    combo: &Combobox,
    ctx: &ComboboxListCtx<'_>,
    theme: &Theme,
    sizes: &ControlSizes,
    density: Density,
) -> AnyElement {
    let flags: Arc<[bool]> = Arc::from(ctx.flags);
    let values: Arc<[SharedString]> = Arc::from(ctx.values);
    let highlighted = ctx.highlighted;
    let state = ctx.state.clone();
    let scroll = ctx.scroll.clone();
    let chrome = *ctx.chrome;
    let rows = Arc::clone(&ctx.rows);
    let row_h = if ctx.has_descriptions {
        (chrome.row_h * 1.45).ceil()
    } else {
        chrome.row_h
    };
    let mut outer = div()
        .id(SharedString::from(format!("{}-list", combo.id)))
        .w_full()
        .rounded(px(theme.frame.radius(FrameTier::Medium)))
        .p(px(chrome.med_pad))
        // The list scrolls itself, then stops the wheel. A canvas behind this
        // menu is a sibling hitbox and would zoom on the same event.
        .on_scroll(|_, window, cx| {
            cx.stop_propagation();
            window.refresh();
        })
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation());

    if values.is_empty() {
        outer = outer.child(
            div()
                .w_full()
                .py(px(sizes.inset_x_compact))
                .px(px(sizes.inset_x_compact))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Text::new(combo.empty_text.clone())
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                ),
        );
        return outer.into_any_element();
    }

    let previews_font = rows.iter().any(|row| {
        matches!(
            row,
            FlatRow::Option { opt, .. } if opt.preview_font.is_some()
        )
    });
    let row_h = if previews_font && !ctx.has_descriptions {
        (row_h * 1.25).ceil()
    } else {
        row_h
    };
    let content_h = rows.len() as f32 * row_h;
    let max_inner_h = (chrome.max_menu_h.as_f32() - chrome.med_pad * 2.0).max(row_h);
    let inner_h = px(content_h.min(max_inner_h));
    let combo_id = combo.id.clone();
    let selected = combo.selected.clone();
    let expanded = combo.expanded;
    let on_select = combo.on_select.clone();
    let on_open = combo.on_open_change.clone();
    let on_toggle_favorite = combo.on_toggle_favorite.clone();
    let theme_c = theme.clone();
    let sizes_c = *sizes;

    let base_handle = scroll.0.borrow().base_handle.clone();
    let edge_opacity = ScrollEdgeOpacity::vertical(&base_handle, theme, SurfaceKind::Floating);

    let ulist = uniform_list(
        SharedString::from(format!("{}-ulist", combo.id)),
        rows.len(),
        move |range, _window, _cx| {
            let mut rendered = Vec::with_capacity(range.len());
            for row_idx in range {
                let Some(item) = rows.get(row_idx) else {
                    continue;
                };
                let row_top = row_idx as f32 * row_h;
                let item_op = edge_opacity.content_span_opacity(row_top, row_top + row_h);
                match item {
                    FlatRow::Group(title) => {
                        let mut grp = div()
                            .w_full()
                            .h(px(row_h))
                            .px(px(sizes_c.inset_x_compact))
                            .flex()
                            .items_center()
                            .child(
                                Text::new(title.clone())
                                    .xs()
                                    .semibold()
                                    .muted()
                                    .theme(theme_c.clone()),
                            );
                        if item_op < 0.999 {
                            grp = grp.opacity(item_op);
                        }
                        rendered.push(grp.into_any_element());
                    }
                    FlatRow::Separator => {
                        let mut sep = div()
                            .w_full()
                            .h(px(row_h))
                            .flex()
                            .items_center()
                            .child(Divider::horizontal().theme(theme_c.clone()));
                        if item_op < 0.999 {
                            sep = sep.opacity(item_op);
                        }
                        rendered.push(sep.into_any_element());
                    }
                    FlatRow::Option { opt_ix, opt } => {
                        let this_ix = *opt_ix;
                        let is_selected = selected.as_ref().is_some_and(|sel| sel == &opt.value);
                        let is_highlighted = highlighted == Some(this_ix);
                        let hover_st = state.clone();
                        let choose_st = state.clone();
                        let choose_flags = Arc::clone(&flags);
                        let choose_values = Arc::clone(&values);
                        let on_select_row = on_select.clone();
                        let on_open_row = on_open.clone();

                        let mut label = Text::new(opt.label.clone())
                            .md()
                            .color(if is_selected {
                                theme_c.button.active_fg
                            } else {
                                theme_c.text.primary
                            })
                            .truncate()
                            .theme(theme_c.clone());
                        if let Some(family) = opt.preview_font.clone() {
                            label = label.font_family(family);
                        }
                        let mut label_col = div().min_w_0().flex().flex_col().child(label);
                        if let Some(desc) = opt.description.clone() {
                            label_col = label_col.child(
                                Text::new(desc)
                                    .xs()
                                    .muted()
                                    .truncate()
                                    .theme(theme_c.clone()),
                            );
                        }

                        let mut left = div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(theme_c.frame.gap(FrameTier::Small)));
                        if let Some(icon) = opt.icon.clone() {
                            left = left.child(
                                Icon::new(icon)
                                    .variant(opt.icon_variant)
                                    .size(px(sizes_c.icon_small))
                                    .color(if is_selected {
                                        theme_c.accent
                                    } else {
                                        theme_c.text.secondary
                                    })
                                    .theme(theme_c.clone()),
                            );
                        }
                        left = left.child(label_col);

                        let mut row = div()
                            .id(SharedString::from(format!(
                                "{}-opt-{}-{}",
                                combo_id, this_ix, opt.value
                            )))
                            .w_full()
                            .h(px(row_h))
                            .px(px(sizes_c.inset_x_compact))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(theme_c.frame.gap(FrameTier::Small)))
                            .rounded(chrome.small_r)
                            .border_1()
                            .border_color(if is_selected {
                                chrome.active_border
                            } else {
                                transparent_hsla()
                            })
                            .when(is_selected, |d| d.bg(chrome.active_bg))
                            .when(is_highlighted && !is_selected, |d| {
                                d.bg(chrome.hover_bg).border_color(chrome.hover_border)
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
                                d.cursor_pointer()
                                    .hover({
                                        let hover_bg = chrome.hover_bg;
                                        let hover_border = if is_selected {
                                            chrome.active_border
                                        } else {
                                            chrome.hover_border
                                        };
                                        move |style| style.bg(hover_bg).border_color(hover_border)
                                    })
                                    .on_mouse_move(move |_, _, cx| {
                                        let Some(st) = &hover_st else {
                                            return;
                                        };
                                        if st.read(cx).highlighted_idx != Some(this_ix) {
                                            st.update(cx, |s, cx| {
                                                s.highlighted_idx = Some(this_ix);
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        cx.stop_propagation();
                                        let Some(st) = &choose_st else {
                                            return;
                                        };
                                        st.update(cx, |s, cx| {
                                            s.highlighted_idx = Some(this_ix);
                                            cx.notify();
                                        });
                                        choose(
                                            st,
                                            &ComboboxChooseCtx {
                                                flags: &choose_flags,
                                                values: &choose_values,
                                                expanded,
                                                on_select: on_select_row.clone(),
                                                on_open: on_open_row.clone(),
                                            },
                                            window,
                                            cx,
                                        );
                                    })
                            })
                            .child(left);

                        if let Some(is_fav) = opt.favorite
                            && let Some(toggle_cb) = on_toggle_favorite.clone()
                        {
                            let fav_val = opt.value.to_string();
                            row = row.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "{}-fav-{}-{}",
                                        combo_id, this_ix, opt.value
                                    )))
                                    .flex_shrink_0()
                                    .p(px(2.0))
                                    .rounded(chrome.small_r)
                                    .cursor_pointer()
                                    .hover({
                                        let hover_bg = chrome.hover_bg;
                                        move |s| s.bg(hover_bg)
                                    })
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        cx.stop_propagation();
                                        toggle_cb(&fav_val, window, cx);
                                    })
                                    .child(
                                        Icon::new("star")
                                            .variant(if is_fav {
                                                IconVariant::Filled
                                            } else {
                                                IconVariant::Outline
                                            })
                                            .size(px(sizes_c.icon_small))
                                            .color(if is_fav {
                                                theme_c.accent
                                            } else {
                                                theme_c.text.secondary
                                            })
                                            .theme(theme_c.clone()),
                                    ),
                            );
                        }

                        rendered.push(row.into_any_element());
                    }
                }
            }
            rendered
        },
    )
    .w_full()
    .h(inner_h)
    .with_sizing_behavior(ListSizingBehavior::Infer)
    .track_scroll(&scroll);

    let list_wrap = div()
        .relative()
        .w_full()
        .h(inner_h)
        .overflow_hidden()
        .rounded(px(theme.frame.radius(FrameTier::Small)))
        .child(ulist)
        .child(
            ScrollEdgeFade::vertical(&base_handle)
                .surface(SurfaceKind::Floating)
                .theme(theme.clone())
                .density(density),
        );

    outer.child(list_wrap).into_any_element()
}

impl RenderOnce for Combobox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.clone(), self.density);
        let sizes = theme.control_sizes(density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        let state = interactive.then(|| {
            window.use_keyed_state(
                SharedString::from(format!("{}-combobox-state", self.id)),
                cx,
                |_, cx| ComboboxState::new(cx),
            )
        });

        if self.expanded
            && self.autofocus
            && let Some(st) = &state
        {
            let mut focus_now = false;
            st.update(cx, |s, _| {
                if !s.focused_once {
                    s.focused_once = true;
                    focus_now = true;
                }
            });
            if focus_now {
                let handle = st.read(cx).focus.clone();
                window.focus(&handle, cx);
            }
        }

        let query = state
            .as_ref()
            .map(|st| st.read(cx).query.clone())
            .unwrap_or_default();
        let is_open = self.expanded || state.as_ref().is_some_and(|st| st.read(cx).open);
        let presence = if self.expanded {
            PresencePhase::Entering { epoch: 1 }
        } else {
            use_presence(
                SharedString::from(format!("{}-cb-presence", self.id)),
                is_open && interactive,
                motion_duration(&theme, MotionDuration::Fast),
                window,
                cx,
            )
        };
        let selected_label = self
            .selected
            .as_ref()
            .and_then(|value| option_label(&self.items, value));
        let field_text = if self.expanded || is_open {
            query.clone()
        } else {
            selected_label.clone().unwrap_or_default().to_string()
        };
        let placeholder = if (self.expanded || is_open) && query.is_empty() {
            selected_label.unwrap_or_else(|| self.placeholder.clone())
        } else {
            self.placeholder.clone()
        };

        let filtered = resolve_combobox_items(
            &self.items,
            self.dynamic_items.as_ref(),
            if is_open { &query } else { "" },
        );
        let flags = enabled_flags(&filtered);
        let values = selectable_values(&filtered);
        let (rows, child_indices, has_descriptions) = flatten_rows(&filtered);
        if let Some(st) = &state
            && is_open
        {
            let current = st.read(cx).highlighted_idx;
            let valid = current
                .filter(|&ix| flags.get(ix).copied() == Some(true))
                .or_else(|| first_enabled_index(&flags));
            if valid != current {
                st.update(cx, |s, _| s.highlighted_idx = valid);
            }
        }
        let highlighted = state
            .as_ref()
            .and_then(|st| st.read(cx).highlighted_idx)
            .filter(|&ix| flags.get(ix).copied() == Some(true))
            .or_else(|| first_enabled_index(&flags));

        let menu_w = self.width.unwrap_or(px(DEFAULT_MENU_WIDTH));
        let chrome = ListChrome {
            row_h: if self.compact {
                sizes.button_md
            } else {
                sizes.list_row
            },
            max_menu_h: self.max_menu_height.unwrap_or_else(|| {
                px(match density {
                    Density::Desktop => DEFAULT_MAX_MENU_HEIGHT_DESKTOP,
                    Density::Touch => DEFAULT_MAX_MENU_HEIGHT_TOUCH,
                })
            }),
            small_r: px(theme.frame.radius(FrameTier::Small)),
            med_pad: theme.frame.padding(FrameTier::Medium),
            hover_bg: to_hsla(theme.button_hover_bg()),
            hover_border: to_hsla(theme.button.border_hover),
            active_bg: to_hsla(theme.button_active_bg()),
            active_border: to_hsla(theme.button.border_active),
        };

        let search_focus = state.as_ref().map(|st| st.read(cx).focus.clone());
        let mut field =
            TextInput::new(SharedString::from(format!("{}-query", self.id)), field_text)
                .icon("search")
                .placeholder(placeholder)
                .clearable(true)
                .invalid(self.invalid)
                .disabled(is_disabled)
                .driven(is_driven)
                .force_state(self.force_state)
                .theme(theme.clone())
                .density(density);
        if self.compact {
            field = field.compact();
        }
        if let Some(handle) = search_focus.clone() {
            field = field.focus_handle(handle);
        }
        if let Some(st) = state.clone() {
            let items = self.items.clone();
            let dynamic_items = self.dynamic_items.clone();
            let st_change = st.clone();
            let on_open_change_typing = self.on_open_change.clone();
            let expanded_change = self.expanded;
            field = field.on_change(move |next, window, cx| {
                let next_flags = enabled_flags(&resolve_combobox_items(
                    &items,
                    dynamic_items.as_ref(),
                    &next,
                ));
                let next_hl = first_enabled_index(&next_flags);
                let was_open = st_change.read(cx).open;
                st_change.update(cx, |s, cx| {
                    s.query = next;
                    s.open = true;
                    s.highlighted_idx = next_hl;
                    s.scroll_handle
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                });
                if !was_open
                    && !expanded_change
                    && let Some(cb) = &on_open_change_typing
                {
                    cb(true, window, cx);
                }
            });
            let st_submit = st.clone();
            let values_submit = values.clone();
            let flags_submit = flags.clone();
            let on_select = self.on_select.clone();
            let on_open = self.on_open_change.clone();
            let expanded = self.expanded;
            field = field.on_submit(move |_, window, cx| {
                choose(
                    &st_submit,
                    &ComboboxChooseCtx {
                        flags: &flags_submit,
                        values: &values_submit,
                        expanded,
                        on_select: on_select.clone(),
                        on_open: on_open.clone(),
                    },
                    window,
                    cx,
                );
            });
            let st_esc = st.clone();
            let on_cancel = self.on_cancel.clone();
            let on_open_esc = self.on_open_change.clone();
            let expanded_esc = self.expanded;
            field = field.on_escape(move |window, cx| {
                if !expanded_esc {
                    let was_open = st_esc.read(cx).open;
                    st_esc.update(cx, |s, cx| {
                        s.open = false;
                        s.query.clear();
                        s.highlighted_idx = None;
                        cx.notify();
                    });
                    if was_open && let Some(cb) = &on_open_esc {
                        cb(false, window, cx);
                    }
                }
                if let Some(cb) = &on_cancel {
                    cb(window, cx);
                }
            });
        }

        let scroll = state
            .as_ref()
            .map(|st| st.read(cx).scroll_handle.clone())
            .unwrap_or_else(UniformListScrollHandle::new);
        let list = ((self.expanded && is_open && interactive)
            || (!self.expanded && presence.is_visible()))
        .then(|| {
            render_list(
                &self,
                &ComboboxListCtx {
                    rows,
                    has_descriptions,
                    flags: &flags,
                    values: &values,
                    highlighted,
                    state: state.clone(),
                    scroll,
                    chrome: &chrome,
                },
                &theme,
                &sizes,
                density,
            )
        });

        let st_keys = state.clone();
        let flags_keys = flags.clone();
        let child_keys = child_indices.clone();
        let query_empty = query.is_empty();
        let key_nav = move |ev: &KeyDownEvent, _: &mut Window, cx: &mut App| {
            if let Some(st) = &st_keys
                && navigate(
                    ev.keystroke.key.as_str(),
                    query_empty,
                    &flags_keys,
                    &child_keys,
                    st,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        };

        if self.expanded {
            let mut panel = Frame::floating()
                .width(menu_w)
                .theme(theme.clone())
                .density(density)
                .child(
                    Frame::medium()
                        .transparent()
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(field),
                );
            if let Some(list) = list {
                panel = panel
                    .child(Divider::horizontal().theme(theme.clone()))
                    .child(list);
            }
            return div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_key_down(key_nav)
                .child(panel)
                .into_any_element();
        }

        let bounds_cell = state
            .as_ref()
            .map(|st| st.read(cx).trigger_bounds.clone())
            .unwrap_or_else(|| Rc::new(Cell::new(None)));
        let track_bounds = bounds_cell.clone();
        let register_press = interactive;
        let st_open = state.clone();
        let on_open = self.on_open_change.clone();
        let mut field_shell = div()
            .relative()
            .w(menu_w)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        track_bounds.set(Some(bounds));
                        if register_press {
                            remember_activatable_hitbox(bounds, window, cx);
                        }
                        bounds
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(field);
        if interactive {
            field_shell =
                field_shell.capture_any_mouse_down(move |ev: &MouseDownEvent, window, cx| {
                    if ev.button != MouseButton::Left {
                        return;
                    }
                    let Some(st) = &st_open else {
                        return;
                    };
                    if !st.read(cx).open {
                        st.update(cx, |s, cx| {
                            s.open = true;
                            s.query.clear();
                            s.highlighted_idx = None;
                            cx.notify();
                        });
                        if let Some(cb) = &on_open {
                            cb(true, window, cx);
                        }
                    }
                });
        }

        let mut popover = None;
        if let Some(list) = list {
            let bounds_out = bounds_cell.clone();
            let on_open_out = self.on_open_change.clone();
            let close_state = state.clone();
            let search_focus_down = search_focus.clone();
            let mut wrapper = div().relative();
            if presence.is_entering() {
                wrapper = wrapper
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
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(handle) = &search_focus_down {
                            window.focus(handle, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(move |ev, window, cx| {
                        if bounds_out
                            .get()
                            .is_some_and(|bounds| bounds.contains(&ev.position))
                        {
                            return;
                        }
                        stop_outside_press(ev.button, true, window, cx);
                        if let Some(st) = &close_state {
                            st.update(cx, |s, cx| {
                                s.open = false;
                                s.query.clear();
                                s.highlighted_idx = None;
                                cx.notify();
                            });
                        }
                        if let Some(cb) = &on_open_out {
                            cb(false, window, cx);
                        }
                    });
            }
            let gap = px(theme.frame.medium.padding);
            let margin = px(layout::CHROME_GAP);
            let est_h = chrome.max_menu_h + px(theme.frame.padding(FrameTier::Large) * 2.0);
            let open_upward = bounds_cell
                .get()
                .is_some_and(|tb| {
                    should_open_upward(tb, window.viewport_size().height, est_h, margin, gap)
                });
            let slide = if open_upward {
                SlideDirection::Up
            } else {
                SlideDirection::Down
            };
            let menu_frame = Frame::floating()
                .width(menu_w)
                .theme(theme.clone())
                .density(density)
                .child(list);
            let wrapper = wrapper.child(with_presence_motion(
                menu_frame,
                SharedString::from(format!("{}-combobox-motion", self.id)),
                presence,
                &theme,
                MotionDuration::Base,
                MotionDuration::Fast,
                slide,
            ));
            let anchor_el = if let Some(tb) = bounds_cell.get() {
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
                    .offset(point(px(0.0), px(sizes.input + theme.frame.medium.padding)))
            };
            popover = Some(
                deferred(anchor_el.snap_to_window_with_margin(margin).child(wrapper))
                    .with_priority(3),
            );
        }

        let mut root = div().relative().w(menu_w).child(field_shell);
        if interactive {
            root = root.on_key_down(key_nav);
        }
        if let Some(pop) = popover {
            root = root.child(pop);
        }
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn combobox_builder_records_expanded_search_panel() {
        let combo = Combobox::new(
            "nodes",
            vec![DropdownOption::new("invert", "Invert").icon("contrast-2")],
            None,
        )
        .placeholder("Search nodes…")
        .empty_text("No nodes accept this socket")
        .width(px(280.0))
        .max_menu_height(px(240.0))
        .expanded(true)
        .autofocus(true);

        assert!(combo.expanded);
        assert!(combo.autofocus);
        assert_eq!(combo.placeholder.as_ref(), "Search nodes…");
        assert_eq!(combo.empty_text.as_ref(), "No nodes accept this socket");
        assert_eq!(combo.width, Some(px(280.0)));
        assert_eq!(combo.items.len(), 1);
    }

    #[test]
    fn combobox_supports_favorite_options_and_flattens_groups() {
        let items = vec![
            DropdownItem::Group("Favorites".into()),
            DropdownItem::Option(DropdownOption::new("Google Sans", "Google Sans").favorite(true)),
            DropdownItem::Separator,
            DropdownItem::Option(DropdownOption::new("Inter", "Inter").favorite(false)),
        ];
        let (rows, child_indices, has_desc) = flatten_rows(&items);
        assert_eq!(rows.len(), 4);
        assert_eq!(child_indices, vec![1, 3]);
        assert!(!has_desc);

        let combo = Combobox::from_items("fonts", items, Some("Google Sans".into()))
            .on_toggle_favorite(|_, _, _| {});
        assert!(combo.on_toggle_favorite.is_some());
    }

    #[test]
    fn resolve_combobox_items_prepends_dynamic_items_only_when_query_non_empty() {
        let items = vec![DropdownItem::Option(DropdownOption::new("rect", "Rectangle"))];
        let dyn_cb: ComboboxDynamicItemsCallback = Rc::new(|q| {
            vec![
                DropdownItem::group("Share Code"),
                DropdownItem::Option(DropdownOption::new(format!("share:{q}"), "Import 1 node")),
            ]
        });

        let empty = resolve_combobox_items(&items, Some(&dyn_cb), "   ");
        assert_eq!(empty.len(), 1);

        let non_empty = resolve_combobox_items(&items, Some(&dyn_cb), "abc");
        assert_eq!(non_empty.len(), 2);
        match &non_empty[1] {
            DropdownItem::Option(opt) => assert_eq!(opt.value.as_ref(), "share:abc"),
            other => panic!("expected Option, got {other:?}"),
        }
    }
}
