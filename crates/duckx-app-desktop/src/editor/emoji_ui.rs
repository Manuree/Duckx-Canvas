//! Unicode Emoji Assets panel browser, inline text insertion, click-to-place ghost,
//! and drag-to-drop placement.

use std::sync::Arc;

use duckx_core::{AddObject, NewObject, Rgba, Text, TextAlign, ToolKind, Transform2D, Vec2};
use gpui::prelude::*;
use gpui::{
    AnyElement, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, px,
};
use gpui_duckx::{
    Density, Elevation, Frame, FrameTier, ScrollEdgeOpacity, SnackbarKind, SurfaceKind,
    Text as UiText, TextInput, Theme, Tooltip, chrome_layout, to_hsla,
};

use super::Editor;
use super::centered_placement_bounds;
use super::custom_svg_ui::{
    library_empty_state, library_grid_metrics, library_recent_section, library_scrollable_body,
    library_visible_row_range,
};
use crate::emoji_library::{EmojiLibrary, MAX_RECENT_EMOJIS, filter_emojis};

const EMOJI_BOX_SIZE: f32 = 80.0;
const EMOJI_FONT_SIZE: f32 = 64.0;
const EMOJI_GRID_BUFFER_ROWS: usize = 4;

#[derive(Clone)]
pub(crate) struct DragEmojiAsset {
    pub(crate) glyph: SharedString,
    pub(crate) name: SharedString,
}

impl Render for DragEmojiAsset {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let (theme, density) = super::ui_theme(cx);
        let glyph = self.glyph.clone();
        let name = self.name.clone();
        Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .theme(theme.clone())
            .density(density)
            .child(div().text_size(px(20.0)).line_height(px(24.0)).child(glyph))
            .child(UiText::new(name).xs().primary().nowrap().theme(theme))
    }
}

pub(crate) struct PendingEmojiPlace {
    pub(crate) glyph: String,
    pub(crate) name: String,
}

pub(crate) struct EmojiUiState {
    pub(crate) library: EmojiLibrary,
    pub(crate) search_query: String,
    pub(crate) search_focus: FocusHandle,
    pub(crate) grid_scroll: ScrollHandle,
    pub(crate) placing: Option<PendingEmojiPlace>,
}

impl EmojiUiState {
    pub(crate) fn new(focus_handle: FocusHandle) -> Self {
        Self {
            library: EmojiLibrary::load(),
            search_query: String::new(),
            search_focus: focus_handle,
            grid_scroll: ScrollHandle::new(),
            placing: None,
        }
    }

    pub(crate) fn reset_transient(&mut self) {
        self.placing = None;
    }

    pub(crate) fn is_placing(&self) -> bool {
        self.placing.is_some()
    }
}

impl Editor {
    pub(super) fn build_emoji_panel_parts(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let sizes = theme.control_sizes(density);
        let gap = theme.frame.gap(FrameTier::Small);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let view = cx.entity();

        let search_input = TextInput::new("emoji-library-search", self.emoji.search_query.clone())
            .icon("search")
            .placeholder("Search emojis...")
            .clearable(true)
            .focus_handle(self.emoji.search_focus.clone())
            .on_change({
                let view = view.clone();
                move |next, _, cx| {
                    view.update(cx, |this, cx| {
                        this.emoji.search_query = next;
                        this.emoji.grid_scroll.set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    });
                }
            })
            .on_escape({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        if !this.emoji.search_query.is_empty() {
                            this.emoji.search_query.clear();
                            this.emoji.grid_scroll.set_offset(point(px(0.0), px(0.0)));
                        } else {
                            this.focus.focus(window, cx);
                        }
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let recent_entries = self.emoji.library.recent_emojis();
        let (cell_size, cols) = library_grid_metrics(density);
        let armed_glyph = self.emoji.placing.as_ref().map(|p| p.glyph.clone());

        let recent_cells: Vec<Option<AnyElement>> = (0..MAX_RECENT_EMOJIS)
            .map(|slot_idx| {
                recent_entries.get(slot_idx).map(|entry| {
                    let active = armed_glyph.as_deref() == Some(entry.glyph);
                    self.emoji_tile(
                        ("emoji-recent-cell", slot_idx),
                        entry.glyph,
                        entry.name,
                        cell_size,
                        active,
                        theme,
                        cx,
                    )
                })
            })
            .collect();

        let recent_section = library_recent_section(
            "emoji-recent",
            recent_cells,
            cell_size,
            cols,
            gap,
            small_r,
            theme,
        );

        let header_extension = Frame::medium()
            .transparent()
            .col()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(search_input)
            .child(recent_section)
            .into_any_element();

        let filtered = filter_emojis(&self.emoji.search_query);
        let row_stride = cell_size + gap;
        let scroll_top = (-self.emoji.grid_scroll.offset().y.as_f32()).max(0.0);
        let viewport_h = window.viewport_size().height.as_f32().max(400.0);
        let total_rows = filtered.len().div_ceil(cols);
        let (start_row, end_row) = library_visible_row_range(
            scroll_top,
            scroll_top + viewport_h,
            0.0,
            total_rows,
            row_stride,
            EMOJI_GRID_BUFFER_ROWS,
        );
        let top_spacer = start_row as f32 * row_stride;
        let bottom_spacer = (total_rows.saturating_sub(end_row)) as f32 * row_stride;

        let scroll_content = if filtered.is_empty() {
            library_empty_state(
                "No matching emojis",
                "Try a different search term",
                gap,
                sizes.bar,
                theme,
            )
        } else {
            let edge_opacity =
                ScrollEdgeOpacity::vertical(&self.emoji.grid_scroll, theme, SurfaceKind::Floating);
            let spacer_gap = if top_spacer > 0.0 { gap } else { 0.0 };
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(gap))
                .when(top_spacer > 0.0, |el| el.child(div().h(px(top_spacer))))
                .children((start_row..end_row).map(|row_idx| {
                    let start_idx = row_idx * cols;
                    let end_idx = (start_idx + cols).min(filtered.len());
                    let row_top = row_idx as f32 * row_stride + spacer_gap;
                    let row_op = edge_opacity.content_span_opacity(row_top, row_top + cell_size);
                    let mut row_el = div()
                        .id(("emoji-grid-row", row_idx))
                        .w_full()
                        .h(px(cell_size))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(gap));
                    if row_op < 0.999 {
                        row_el = row_el.opacity(row_op);
                    }
                    for (col_idx, entry) in filtered[start_idx..end_idx].iter().enumerate() {
                        let active = armed_glyph.as_deref() == Some(entry.glyph);
                        row_el = row_el.child(self.emoji_tile(
                            ("emoji-grid-cell", start_idx + col_idx),
                            entry.glyph,
                            entry.name,
                            cell_size,
                            active,
                            theme,
                            cx,
                        ));
                    }
                    row_el
                }))
                .when(bottom_spacer > 0.0, |el| {
                    el.child(div().h(px(bottom_spacer)))
                })
                .into_any_element()
        };

        let body = library_scrollable_body(
            "emoji-grid-scroll",
            "emoji-grid-scrollbar",
            &self.emoji.grid_scroll,
            scroll_content,
            theme,
            density,
        );

        (header_extension, body)
    }

    #[allow(clippy::too_many_arguments)]
    fn emoji_tile(
        &self,
        id: (&'static str, usize),
        glyph: &'static str,
        name: &'static str,
        cell_size: f32,
        active: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let active_bg = to_hsla(theme.button_active_bg());
        let border_col = to_hsla(if active {
            theme.accent
        } else {
            theme.border.opacity(0.6)
        });
        let drag_payload = DragEmojiAsset {
            glyph: SharedString::from(glyph),
            name: SharedString::from(name),
        };
        let view = cx.entity();

        div()
            .id(id)
            .w(px(cell_size))
            .h(px(cell_size))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(small_r)
            .border_1()
            .border_color(border_col)
            .bg(if active {
                active_bg
            } else {
                to_hsla(gpui_duckx::Color::TRANSPARENT)
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip({
                let tip_theme = theme.clone();
                move |_, cx| Tooltip::new(name).theme(tip_theme.clone()).into_view(cx)
            })
            .on_drag(drag_payload, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| {
                    this.on_emoji_tile_clicked(glyph, name, window, cx);
                });
            })
            .child(div().text_size(px(20.0)).line_height(px(24.0)).child(glyph))
            .into_any_element()
    }

    pub(super) fn on_emoji_tile_clicked(
        &mut self,
        glyph: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.inline_edit.session.clone() {
            let text = glyph.to_string();
            self.emoji.library.note_used(glyph);
            cx.notify();
            window.defer(cx, move |window, cx| {
                session.update(cx, |session, cx| {
                    session.insert_text(&text, window, cx);
                    session.focus_handle.focus(window, cx);
                });
            });
            return;
        }
        self.arm_emoji_placement(glyph, name, window, cx);
    }

    pub(super) fn arm_emoji_placement(
        &mut self,
        glyph: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_asset_placements();
        self.nodes.close_popovers();
        self.drag = None;
        self.emoji.placing = Some(PendingEmojiPlace {
            glyph: glyph.to_string(),
            name: name.to_string(),
        });
        let cursor = window.mouse_position();
        self.placement_cursor = Some(Vec2::new(cursor.x.as_f32(), cursor.y.as_f32()));
        self.set_tool("select", window, cx);
        self.show_toast(
            SnackbarKind::Info,
            format!("Selected \"{glyph}\". Click canvas to place."),
            cx,
        );
        cx.notify();
    }

    pub(super) fn complete_emoji_place(
        &mut self,
        screen: Vec2,
        keep_armed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.emoji.placing.take() else {
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let _ = self.place_emoji_at_world(&pending.glyph, &pending.name, world, cx);
        if keep_armed {
            self.emoji.placing = Some(pending);
        }
        cx.notify();
    }

    pub(super) fn place_emoji_at_world(
        &mut self,
        glyph: &str,
        name: &str,
        world_center: Vec2,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = Text {
            content: Arc::from(glyph),
            width: EMOJI_BOX_SIZE,
            height: EMOJI_BOX_SIZE,
            font_family: None,
            font_size: EMOJI_FONT_SIZE,
            line_height: EMOJI_BOX_SIZE,
            letter_spacing: 0.0,
            kerning: true,
            color: Rgba::new(1.0, 1.0, 1.0, 1.0),
            fill: Rgba::TRANSPARENT,
            stroke: Rgba::TRANSPARENT,
            stroke_width: 0.0,
            border_dashed: false,
            border_dash_length: 8.0,
            border_dash_gap: 6.0,
            corner_radius: 0.0,
            padding: 0.0,
            weight: 400.0,
            italic: false,
            strikethrough: false,
            align: TextAlign::Center,
            spans: Vec::new(),
            url: None,
        };
        let origin = Vec2::new(
            world_center.x - EMOJI_BOX_SIZE * 0.5,
            world_center.y - EMOJI_BOX_SIZE * 0.5,
        );
        if self
            .session
            .exec(AddObject {
                name: name.to_string(),
                object: NewObject::Text(text),
                transform: Transform2D {
                    translation: origin,
                    ..Transform2D::IDENTITY
                },
                parent: None,
            })
            .is_done()
        {
            self.emoji.library.note_used(glyph);
            self.session.set_tool(ToolKind::Select);
            cx.notify();
            true
        } else {
            self.show_toast(SnackbarKind::Error, "Couldn't place emoji", cx);
            false
        }
    }

    pub(super) fn emoji_place_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let place = self.emoji.placing.as_ref()?;
        let cursor = self.placement_cursor?;
        let zoom = self.session.context().viewport().zoom();
        let bounds =
            centered_placement_bounds(cursor, Vec2::new(EMOJI_BOX_SIZE, EMOJI_BOX_SIZE), zoom);
        let accent = to_hsla(theme.accent);
        let font_px = (EMOJI_FONT_SIZE * zoom).clamp(12.0, 256.0);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .absolute()
                        .left(bounds.origin.x)
                        .top(bounds.origin.y)
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .border_1()
                        .border_dashed()
                        .border_color(accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .text_size(px(font_px))
                                .line_height(bounds.size.height)
                                .opacity(0.92)
                                .child(place.glyph.clone()),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn handle_emoji_drop(
        &mut self,
        drag: &DragEmojiAsset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = window.mouse_position();
        let viewport_w = window.viewport_size().width.as_f32();
        if self.chrome.assets_open
            && cursor.x.as_f32() >= viewport_w - chrome_layout::ASSETS_PANEL_WIDTH
        {
            return;
        }
        let screen = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        if self.place_emoji_at_world(drag.glyph.as_ref(), drag.name.as_ref(), world, cx) {
            self.emoji.placing = None;
            self.set_tool("select", window, cx);
            self.focus.focus(window, cx);
        }
    }
}
