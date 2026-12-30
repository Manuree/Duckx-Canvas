//! In-place text editor for one canvas text object.
//!
//! The document stores the string. This view owns the caret, the selection,
//! and the IME marked range, then reports the resulting string upward.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Element, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    IntoElement, KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, Style, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, actions, div, fill, point, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::project::TextPaint;

actions!(
    canvas_text,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Newline,
        Tab,
        Paste,
        Copy,
        Cut,
    ]
);

pub fn bind_text_keys(cx: &mut App) {
    let context = Some("CanvasText");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Newline, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("tab", Tab, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("cmd-v", Paste, context),
    ]);
}

struct LaidLine {
    y: Pixels,
    line: WrappedLine,
    byte_start: usize,
}

/// Atomic inline pill/badge rendered inside [`TextSession`] around a byte range
/// (for example, an object reference picked from the canvas into Prompt Palette).
#[derive(Clone, Debug, PartialEq)]
pub struct InlinePill {
    pub range: Range<usize>,
    pub id: String,
    pub bg: gpui::Hsla,
    pub fg: gpui::Hsla,
}

type TextChangeCallback = Rc<dyn Fn(Range<usize>, &str, &mut Window, &mut App)>;
type TextSessionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct TextSession {
    pub focus_handle: FocusHandle,
    content: gpui::SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    inline_pills: Vec<InlinePill>,
    is_selecting: bool,
    on_change: TextChangeCallback,
    on_finish: TextSessionCallback,
    on_cancel: Option<TextSessionCallback>,
    pub frame: Bounds<Pixels>,
    pub appearance: TextPaint,
    pub single_line: bool,
    pub submit_on_enter: bool,
    pub fill_parent: bool,
    pub element_id: gpui::SharedString,
    pub placeholder: Option<gpui::SharedString>,
    pub placeholder_color: Option<gpui::Hsla>,
    pub caret_color: Option<gpui::Hsla>,
    pub tab_inserts_spaces: bool,
    scroll_y: Pixels,
    max_scroll: Pixels,
    keep_caret_in_view: bool,
    drag_mouse_pos: Option<Point<Pixels>>,
    autoscroll_active: bool,
    laid: Vec<LaidLine>,
    last_bounds: Option<Bounds<Pixels>>,
}

impl TextSession {
    pub fn new(
        cx: &mut Context<Self>,
        content: String,
        select_all: bool,
        on_change: impl Fn(Range<usize>, &str, &mut Window, &mut App) + 'static,
        on_finish: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let len = content.len();
        Self {
            focus_handle: cx.focus_handle(),
            content: content.into(),
            selected_range: if select_all { 0..len } else { len..len },
            selection_reversed: false,
            marked_range: None,
            inline_pills: Vec::new(),
            is_selecting: false,
            on_change: Rc::new(on_change),
            on_finish: Rc::new(on_finish),
            on_cancel: None,
            frame: Bounds::default(),
            appearance: TextPaint::default(),
            single_line: false,
            submit_on_enter: false,
            fill_parent: false,
            element_id: "canvas-text-editor".into(),
            placeholder: None,
            placeholder_color: None,
            caret_color: None,
            tab_inserts_spaces: false,
            scroll_y: px(0.0),
            max_scroll: px(0.0),
            keep_caret_in_view: false,
            drag_mouse_pos: None,
            autoscroll_active: false,
            laid: Vec::new(),
            last_bounds: None,
        }
    }

    pub fn set_on_cancel(&mut self, cb: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_cancel = Some(Rc::new(cb));
    }

    pub fn set_content(&mut self, content: String, selected: Range<usize>, cx: &mut Context<Self>) {
        let len = content.len();
        let start = floor_char_boundary(&content, selected.start.min(len));
        let end = ceil_char_boundary(&content, selected.end.min(len)).max(start);
        self.content = content.into();
        self.selected_range = start..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.inline_pills.clear();
        self.keep_caret_in_view = true;
        cx.notify();
    }

    pub fn inline_pills(&self) -> &[InlinePill] {
        &self.inline_pills
    }

    #[allow(dead_code)]
    pub fn clear_inline_pills(&mut self) {
        self.inline_pills.clear();
    }

    /// Inserts an atomic inline pill badge at the active caret/selection, keeping
    /// `on_change` synchronized with the backing string.
    pub fn insert_inline_pill(
        &mut self,
        id: String,
        label: &str,
        bg: gpui::Hsla,
        fg: gpui::Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let collapsed: String = label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("\u{00A0}");
        let clean = if collapsed.is_empty() {
            "object".to_string()
        } else {
            collapsed
        };
        let pill_text = format!("\u{00A0}{clean}\u{00A0}");

        let base_range = self
            .marked_range
            .clone()
            .unwrap_or_else(|| self.selected_range.clone());
        let expanded = self.expand_range_for_pills(base_range);
        let insert_start = floor_char_boundary(&self.content, expanded.start);
        let insert_end = ceil_char_boundary(&self.content, expanded.end).max(insert_start);

        let needs_leading = insert_start > 0
            && self.content[..insert_start]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_whitespace());
        let needs_trailing = insert_end == self.content.len()
            || self.content[insert_end..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace());

        let mut full_insert = String::with_capacity(
            pill_text.len() + usize::from(needs_leading) + usize::from(needs_trailing),
        );
        if needs_leading {
            full_insert.push(' ');
        }
        let leading_len = full_insert.len();
        full_insert.push_str(&pill_text);
        if needs_trailing {
            full_insert.push(' ');
        }

        let pill_start = insert_start + leading_len;
        let pill_end = pill_start + pill_text.len();

        self.replace_text_in_range(Some(self.range_to_utf16(&(insert_start..insert_end))), &full_insert, window, cx);
        self.inline_pills.push(InlinePill {
            range: pill_start..pill_end,
            id,
            bg,
            fg,
        });
        self.inline_pills.sort_by_key(|p| p.range.start);
        cx.notify();
    }

    fn expand_range_for_pills(&self, range: Range<usize>) -> Range<usize> {
        let mut start = range.start;
        let mut end = range.end;
        for pill in &self.inline_pills {
            let overlaps = if start == end {
                pill.range.start < start && start < pill.range.end
            } else {
                pill.range.start < end && start < pill.range.end
            };
            if overlaps {
                start = start.min(pill.range.start);
                end = end.max(pill.range.end);
            }
        }
        start..end
    }

    fn snap_offset_outside_pills(&self, offset: usize) -> usize {
        for pill in &self.inline_pills {
            if pill.range.start < offset && offset < pill.range.end {
                let to_start = offset - pill.range.start;
                let to_end = pill.range.end - offset;
                return if to_start < to_end {
                    pill.range.start
                } else {
                    pill.range.end
                };
            }
        }
        offset
    }

    pub fn content(&self) -> &str {
        self.content.as_ref()
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn insert_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    fn emit(&self, range: Range<usize>, replacement: &str, window: &mut Window, cx: &mut App) {
        (self.on_change)(range, replacement, window, cx);
    }

    fn invoke_after_update(
        &self,
        callback: TextSessionCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.defer(cx, move |window, cx| callback(window, cx));
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = self.snap_offset_outside_pills(offset.min(self.content.len()));
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.keep_caret_in_view = true;
        cx.notify();
    }

    fn select_to_inner(&mut self, offset: usize, keep_caret_in_view: bool, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        if keep_caret_in_view {
            self.keep_caret_in_view = true;
        }
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.select_to_inner(offset, true, cx);
    }

    fn select_to_keeping_scroll(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.select_to_inner(offset, false, cx);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        if let Some(pill) = self
            .inline_pills
            .iter()
            .find(|p| p.range.start < offset && offset <= p.range.end)
        {
            return pill.range.start;
        }
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        if let Some(pill) = self
            .inline_pills
            .iter()
            .find(|p| p.range.start <= offset && offset < p.range.end)
        {
            return pill.range.end;
        }
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    fn line_bounds(&self, offset: usize) -> Range<usize> {
        let offset = offset.min(self.content.len());
        let start = self.content[..offset]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let end = self.content[offset..]
            .find('\n')
            .map(|index| offset + index)
            .unwrap_or(self.content.len());
        start..end
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.line_bounds(self.cursor_offset()).start;
        self.move_to(start, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let end = self.line_bounds(self.cursor_offset()).end;
        self.move_to(end, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1.0, false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1.0, false, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1.0, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1.0, true, cx);
    }

    fn move_vertical(&mut self, rows: f32, extend_selection: bool, cx: &mut Context<Self>) {
        let Some(local) = self.local_point(self.cursor_offset()) else {
            let bounds = self.line_bounds(self.cursor_offset());
            let target = if rows < 0.0 {
                self.previous_boundary(bounds.start.saturating_sub(1))
            } else {
                self.next_boundary(bounds.end)
            };
            if extend_selection {
                self.select_to(target, cx);
            } else {
                self.move_to(target, cx);
            }
            return;
        };
        let next = point(
            local.x,
            local.y + px(self.appearance.line_height.as_f32() * rows),
        );
        let target = self.index_for_local(next);
        if extend_selection {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.single_line || (self.submit_on_enter && !window.modifiers().shift) {
            self.invoke_after_update(self.on_finish.clone(), window, cx);
        } else {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_inserts_spaces {
            self.replace_text_in_range(None, "    ", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.focus_handle.focus(window, cx);
        self.is_selecting = true;
        self.drag_mouse_pos = Some(event.position);
        let index = self.index_for_window(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
        self.drag_mouse_pos = None;
        self.autoscroll_active = false;
    }

    fn on_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.single_line {
            return;
        }
        cx.stop_propagation();
        let delta_y = event.delta.pixel_delta(self.appearance.line_height).y;
        if delta_y != px(0.0) {
            self.keep_caret_in_view = false;
            let next = (self.scroll_y - delta_y).clamp(px(0.0), self.max_scroll);
            if next != self.scroll_y {
                self.scroll_y = next;
                cx.notify();
            }
        }
    }

    fn ensure_drag_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.autoscroll_active {
            return;
        }
        self.autoscroll_active = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |session, cx| session.step_drag_autoscroll(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn step_drag_autoscroll(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_selecting || self.single_line {
            self.autoscroll_active = false;
            return false;
        }
        let (Some(pos), Some(bounds)) = (self.drag_mouse_pos, self.last_bounds) else {
            self.autoscroll_active = false;
            return false;
        };
        let top = bounds.origin.y;
        let bottom = bounds.origin.y + bounds.size.height;
        let Some(delta) = drag_autoscroll_step(pos.y, top, bottom) else {
            self.autoscroll_active = false;
            return false;
        };
        let next_scroll = (self.scroll_y + delta).clamp(px(0.0), self.max_scroll);
        let at_limit = next_scroll == self.scroll_y;
        self.scroll_y = next_scroll;
        self.keep_caret_in_view = false;
        if at_limit {
            let target = if delta < px(0.0) {
                0
            } else {
                self.content.len()
            };
            self.select_to_keeping_scroll(target, cx);
            self.autoscroll_active = false;
            return false;
        }
        let probe_y = if delta < px(0.0) {
            top + px(2.0)
        } else {
            bottom - px(2.0)
        };
        let index = self.index_for_window(point(pos.x, probe_y));
        self.select_to_keeping_scroll(index, cx);
        true
    }

    fn handle_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) || !event.dragging() {
            self.is_selecting = false;
            self.drag_mouse_pos = None;
            self.autoscroll_active = false;
            return;
        }
        self.drag_mouse_pos = Some(event.position);
        if !self.single_line
            && let Some(bounds) = self.last_bounds
        {
            let top = bounds.origin.y;
            let bottom = bounds.origin.y + bounds.size.height;
            if event.position.y < top || event.position.y > bottom {
                if self.max_scroll > px(0.0) {
                    let probe_y = if event.position.y < top {
                        top + px(2.0)
                    } else {
                        bottom - px(2.0)
                    };
                    let index = self.index_for_window(point(event.position.x, probe_y));
                    self.select_to_keeping_scroll(index, cx);
                    self.ensure_drag_autoscroll(cx);
                } else {
                    self.select_to(self.index_for_window(event.position), cx);
                }
                return;
            }
        }
        self.select_to(self.index_for_window(event.position), cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let chord = mods.control || mods.platform;
        if key == "escape" && !chord && !mods.alt {
            cx.stop_propagation();
            let callback = self
                .on_cancel
                .clone()
                .unwrap_or_else(|| self.on_finish.clone());
            self.invoke_after_update(callback, window, cx);
        }
        // Let other key-down events finish propagating without `stop_propagation()`:
        // `gpui_windows` only runs `TranslateMessage` (which produces `WM_CHAR` and IME
        // composition events for `EntityInputHandler`) when key-down is not consumed.
    }

    fn index_for_window(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return self.content.len();
        };
        self.index_for_local(point(
            position.x - bounds.origin.x,
            position.y - bounds.origin.y,
        ))
    }

    fn wrap_width(&self) -> Pixels {
        let bounds = self.last_bounds.unwrap_or(self.frame);
        wrap_width_for_bounds(bounds, self.appearance.padding_x)
    }

    fn index_for_local(&self, local: Point<Pixels>) -> usize {
        if self.laid.is_empty() {
            return 0;
        }
        let local_y = local.y + self.scroll_y;
        if local_y < px(0.0) {
            return 0;
        }
        let last = self.laid.last().unwrap();
        let last_bottom =
            last.y + self.appearance.line_height * (last.line.wrap_boundaries().len() as f32 + 1.0);
        if local_y >= last_bottom {
            return self.content.len();
        }
        let mut chosen = self.laid.len() - 1;
        for (index, row) in self.laid.iter().enumerate() {
            let rows = row.line.wrap_boundaries().len() as f32 + 1.0;
            if local_y < row.y + self.appearance.line_height * rows {
                chosen = index;
                break;
            }
        }
        let row = &self.laid[chosen];
        let visual_lines = row.line.wrap_boundaries().len() + 1;
        let inside_y = clamp_local_row_y(local_y, row.y, visual_lines, self.appearance.line_height);
        let visual_ix = if self.appearance.line_height > px(0.0) {
            ((inside_y / self.appearance.line_height).floor() as usize)
                .min(row.line.wrap_boundaries().len())
        } else {
            0
        };
        let wrap_width = self.wrap_width();
        let (_, _, start_x, end_x) = visual_line_span(&row.line, visual_ix);
        let offset_x = align_offset_x(
            self.appearance.align,
            wrap_width,
            (end_x - start_x).max(px(0.0)),
        );
        let inside = point(local.x - self.appearance.padding_x - offset_x, inside_y);
        let index = resolve_position_result(
            row.line
                .closest_index_for_position(inside, self.appearance.line_height),
        );
        self.snap_offset_outside_pills((row.byte_start + index).min(self.content.len()))
    }

    fn local_point(&self, offset: usize) -> Option<Point<Pixels>> {
        let row = self
            .laid
            .iter()
            .rev()
            .find(|row| row.byte_start <= offset)?;
        let local = row
            .line
            .position_for_index(offset - row.byte_start, self.appearance.line_height)?;
        let visual_ix = if self.appearance.line_height > px(0.0) {
            ((local.y / self.appearance.line_height).round() as usize)
                .min(row.line.wrap_boundaries().len())
        } else {
            0
        };
        let (_, _, start_x, end_x) = visual_line_span(&row.line, visual_ix);
        let offset_x = align_offset_x(
            self.appearance.align,
            self.wrap_width(),
            (end_x - start_x).max(px(0.0)),
        );
        Some(point(
            self.appearance.padding_x + offset_x + local.x,
            row.y + local.y,
        ))
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        offset_from_utf16_in(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for TextSession {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        let end = range.end.min(self.content.len());
        let start = range.start.min(end);
        actual_range.replace(self.range_to_utf16(&(start..end)));
        Some(self.content[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let cleaned;
        let replacement = if self.single_line && new_text.contains(['\r', '\n']) {
            cleaned = new_text.replace(['\r', '\n'], "");
            cleaned.as_str()
        } else {
            new_text
        };
        let applied = self.splice(range, replacement, None);
        cx.notify();
        self.emit(applied, replacement, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let applied = self.splice(range, new_text, new_selected_range_utf16);
        cx.notify();
        self.emit(applied, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let start = self.local_point(range.start)?;
        let end = self.local_point(range.end).unwrap_or(start);
        Some(Bounds::from_corners(
            point(
                bounds.origin.x + start.x,
                bounds.origin.y + start.y - self.scroll_y,
            ),
            point(
                bounds.origin.x + end.x.max(start.x + px(1.0)),
                bounds.origin.y + start.y - self.scroll_y + self.appearance.line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let local = point(at.x - bounds.origin.x, at.y - bounds.origin.y);
        Some(self.offset_to_utf16(self.index_for_local(local)))
    }
}

impl TextSession {
    fn splice(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
    ) -> Range<usize> {
        let expanded = self.expand_range_for_pills(range);
        let start = floor_char_boundary(&self.content, expanded.start);
        let end = ceil_char_boundary(&self.content, expanded.end).max(start);
        let mut next = String::with_capacity(self.content.len() - (end - start) + new_text.len());
        next.push_str(&self.content[..start]);
        next.push_str(new_text);
        next.push_str(&self.content[end..]);
        self.content = next.into();
        let delta = new_text.len() as isize - (end - start) as isize;
        self.inline_pills.retain_mut(|pill| {
            let overlaps = if start == end {
                pill.range.start < start && start < pill.range.end
            } else {
                pill.range.start < end && start < pill.range.end
            };
            if overlaps {
                return false;
            }
            if pill.range.start >= end {
                let ns = (pill.range.start as isize + delta).max(0) as usize;
                let ne = (pill.range.end as isize + delta).max(ns as isize) as usize;
                pill.range = ns..ne;
            }
            true
        });
        if new_text.is_empty() {
            self.marked_range = None;
        } else if new_selected_utf16.is_some() {
            self.marked_range = Some(start..start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_utf16
            .as_ref()
            .map(|range| range_from_utf16_in(new_text, range))
            .map(|range| start + range.start..start + range.end)
            .unwrap_or(start + new_text.len()..start + new_text.len());
        self.selection_reversed = false;
        self.keep_caret_in_view = true;
        start..end
    }
}

struct TextSurface {
    session: Entity<TextSession>,
}

struct SurfacePrepaint {
    lines: Vec<LaidLine>,
    placeholder_lines: Vec<WrappedLine>,
    placeholder_color: gpui::Hsla,
    pills: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    scroll_y: Pixels,
    max_scroll: Pixels,
}

impl Element for TextSurface {
    type RequestLayoutState = ();
    type PrepaintState = SurfacePrepaint;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let session = self.session.read(cx);
        let appearance = session.appearance.clone();
        let content = session.content.clone();
        let selected = session.selected_range.clone();
        let marked = session.marked_range.clone();
        let inline_pills = session.inline_pills.clone();
        let cursor = session.cursor_offset();

        let runs = text_runs(&content, marked.as_ref(), &inline_pills, &appearance);
        let wrap = (bounds.size.width - appearance.padding_x * 2.0).max(px(1.0));
        let shaped = window
            .text_system()
            .shape_text(
                content.clone(),
                appearance.font_size,
                &runs,
                Some(wrap),
                None,
            )
            .unwrap_or_default();

        let mut lines = Vec::new();
        let mut byte = 0usize;
        let mut y = appearance.padding_y;
        for line in shaped {
            let height = line.size(appearance.line_height).height;
            let len = line.len();
            lines.push(LaidLine {
                y,
                line,
                byte_start: byte,
            });
            byte += len + 1;
            y += height;
        }

        let (scroll_y, max_scroll) = if session.single_line {
            (px(0.0), px(0.0))
        } else {
            let total_h =
                (y + appearance.padding_y).max(appearance.padding_y * 2.0 + appearance.line_height);
            let max_scroll = (total_h - bounds.size.height).max(px(0.0));
            let caret_y = caret_local(&lines, cursor, &appearance, wrap).map(|(_, cy)| cy);
            let next_scroll = compute_next_scroll_y(
                session.scroll_y,
                max_scroll,
                session.keep_caret_in_view,
                caret_y,
                appearance.line_height,
                appearance.padding_y,
                bounds.size.height,
            );
            (next_scroll, max_scroll)
        };

        let pills = pill_quads(&lines, &inline_pills, &appearance, bounds, wrap, scroll_y);
        let selection = selection_quads(&lines, &selected, &appearance, bounds, wrap, scroll_y);
        let caret_color = session.caret_color.unwrap_or(appearance.color);
        let caret = if selected.is_empty() {
            caret_quad(
                &lines,
                cursor,
                &appearance,
                caret_color,
                bounds,
                wrap,
                scroll_y,
            )
        } else {
            None
        };
        let placeholder_color = session
            .placeholder_color
            .unwrap_or_else(|| appearance.color.opacity(0.45));
        let placeholder_lines = if content.is_empty()
            && let Some(ph) = session.placeholder.clone()
            && !ph.is_empty()
        {
            let ph_runs = vec![TextRun {
                len: ph.len(),
                font: gpui::Font {
                    family: appearance.font_family.clone(),
                    weight: gpui::FontWeight(appearance.weight),
                    style: if appearance.italic {
                        gpui::FontStyle::Italic
                    } else {
                        gpui::FontStyle::Normal
                    },
                    ..Default::default()
                },
                color: placeholder_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            window
                .text_system()
                .shape_text(ph, appearance.font_size, &ph_runs, Some(wrap), None)
                .unwrap_or_default()
                .into_vec()
        } else {
            Vec::new()
        };
        SurfacePrepaint {
            lines,
            placeholder_lines,
            placeholder_color,
            pills,
            caret,
            selection,
            scroll_y,
            max_scroll,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.session.read(cx).focus_handle.clone();
        let appearance = self.session.read(cx).appearance.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.session.clone()),
            cx,
        );
        for quad in prepaint.pills.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }
        let x = bounds.origin.x + appearance.padding_x;
        let view_top = bounds.origin.y;
        let view_bottom = bounds.origin.y + bounds.size.height;
        if !prepaint.placeholder_lines.is_empty() {
            let mut ph_y = appearance.padding_y;
            for line in &prepaint.placeholder_lines {
                let origin = point(x, bounds.origin.y + ph_y);
                let row_h = line.size(appearance.line_height).height;
                let row_bounds = Bounds {
                    origin,
                    size: size(
                        (bounds.size.width - appearance.padding_x * 2.0).max(px(1.0)),
                        row_h.max(appearance.line_height),
                    ),
                };
                let _ = line.paint(
                    origin,
                    appearance.line_height,
                    appearance.align,
                    Some(row_bounds),
                    window,
                    cx,
                );
                ph_y += row_h;
            }
        }
        let _ = prepaint.placeholder_color;
        for row in &prepaint.lines {
            let origin = point(x, bounds.origin.y + row.y - prepaint.scroll_y);
            let row_h = appearance.line_height * (row.line.wrap_boundaries().len() as f32 + 1.0);
            if origin.y + row_h < view_top || origin.y > view_bottom {
                continue;
            }
            let row_bounds = Bounds {
                origin,
                size: size(
                    (bounds.size.width - appearance.padding_x * 2.0).max(px(1.0)),
                    appearance.line_height,
                ),
            };
            let _ = row.line.paint(
                origin,
                appearance.line_height,
                appearance.align,
                Some(row_bounds),
                window,
                cx,
            );
        }
        if focus.is_focused(window)
            && let Some(caret) = prepaint.caret.take()
        {
            window.paint_quad(caret);
        }
        let lines = std::mem::take(&mut prepaint.lines);
        let scroll_y = prepaint.scroll_y;
        let max_scroll = prepaint.max_scroll;
        self.session.update(cx, |session, _| {
            session.laid = lines;
            session.last_bounds = Some(bounds);
            session.scroll_y = scroll_y;
            session.max_scroll = max_scroll;
            session.keep_caret_in_view = false;
        });

        let session_move = self.session.clone();
        window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Capture || !session_move.read(cx).is_selecting {
                return;
            }
            cx.stop_propagation();
            session_move.update(cx, |session, cx| {
                session.handle_drag_move(ev, window, cx);
            });
        });

        let session_up = self.session.clone();
        window.on_mouse_event::<MouseUpEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Capture
                || ev.button != MouseButton::Left
                || !session_up.read(cx).is_selecting
            {
                return;
            }
            cx.stop_propagation();
            session_up.update(cx, |session, cx| {
                session.on_mouse_up(ev, window, cx);
            });
        });
    }
}

impl Render for TextSession {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut el = div().id(self.element_id.clone());
        if self.fill_parent {
            el = el.size_full();
        } else {
            let frame = self.frame;
            el = el
                .absolute()
                .left(frame.origin.x)
                .top(frame.origin.y)
                .w(frame.size.width)
                .h(frame.size.height.max(px(1.0)));
        }
        el.overflow_hidden()
            .key_context("CanvasText")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(TextSurface {
                session: cx.entity(),
            })
    }
}

impl Focusable for TextSession {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn offset_from_utf16_in(text: &str, offset: usize) -> usize {
    let mut utf8 = 0;
    let mut utf16 = 0;
    for ch in text.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

fn range_from_utf16_in(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = offset_from_utf16_in(text, range.start);
    let end = offset_from_utf16_in(text, range.end).max(start);
    start..end
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn text_runs(
    content: &str,
    marked: Option<&Range<usize>>,
    inline_pills: &[InlinePill],
    appearance: &TextPaint,
) -> Vec<TextRun> {
    let len = content.len();
    if len == 0 {
        return vec![appearance.run(0)];
    }
    let marked_bounds = marked.and_then(|range| {
        let start = floor_char_boundary(content, range.start);
        let end = ceil_char_boundary(content, range.end).max(start);
        (start < end).then_some(start..end)
    });
    if appearance.spans.is_empty() && marked_bounds.is_none() && inline_pills.is_empty() {
        return vec![appearance.run(len)];
    }
    let mut cuts = Vec::with_capacity(appearance.spans.len() * 2 + inline_pills.len() * 2 + 4);
    cuts.push(0);
    cuts.push(len);
    for span in &appearance.spans {
        let start = floor_char_boundary(content, span.start);
        let end = ceil_char_boundary(content, span.end).max(start);
        if start < end {
            cuts.push(start);
            cuts.push(end);
        }
    }
    for pill in inline_pills {
        let start = floor_char_boundary(content, pill.range.start);
        let end = ceil_char_boundary(content, pill.range.end).max(start);
        if start < end {
            cuts.push(start);
            cuts.push(end);
        }
    }
    if let Some(m) = &marked_bounds {
        cuts.push(m.start);
        cuts.push(m.end);
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut runs = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let mut color = appearance.color;
        let mut weight = appearance.weight;
        let mut italic = appearance.italic;
        let mut strikethrough = appearance.strikethrough;
        for span in &appearance.spans {
            let start = floor_char_boundary(content, span.start);
            let end = ceil_char_boundary(content, span.end).max(start);
            if start <= a && b <= end {
                if let Some(c) = span.color {
                    color = c;
                }
                if let Some(w) = span.weight {
                    weight = w;
                }
                if let Some(i) = span.italic {
                    italic = i;
                }
                if let Some(s) = span.strikethrough {
                    strikethrough = s;
                }
            }
        }
        for pill in inline_pills {
            let start = floor_char_boundary(content, pill.range.start);
            let end = ceil_char_boundary(content, pill.range.end).max(start);
            if start <= a && b <= end {
                color = pill.fg;
                weight = 500.0;
            }
        }
        let mut run = appearance.run_with(b - a, color, weight, italic, strikethrough);
        if let Some(m) = &marked_bounds
            && m.start <= a
            && b <= m.end
        {
            run.underline = Some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.0),
                wavy: false,
            });
        }
        runs.push(run);
    }
    if runs.is_empty() {
        runs.push(appearance.run(len));
    }
    runs
}

fn resolve_position_result(result: Result<usize, usize>) -> usize {
    result.unwrap_or_else(|edge| edge)
}

fn wrap_width_for_bounds(bounds: Bounds<Pixels>, padding_x: Pixels) -> Pixels {
    (bounds.size.width - padding_x * 2.0).max(px(1.0))
}

fn compute_next_scroll_y(
    current: Pixels,
    max_scroll: Pixels,
    keep_caret_in_view: bool,
    caret_y: Option<Pixels>,
    line_height: Pixels,
    pad: Pixels,
    viewport_height: Pixels,
) -> Pixels {
    let mut next_scroll = current.clamp(px(0.0), max_scroll);
    if keep_caret_in_view
        && max_scroll > px(0.0)
        && let Some(cy) = caret_y
    {
        if cy < next_scroll + pad {
            next_scroll = (cy - pad).max(px(0.0));
        } else if cy + line_height + pad > next_scroll + viewport_height {
            next_scroll = (cy + line_height + pad - viewport_height).min(max_scroll);
        }
    }
    next_scroll
}

fn drag_autoscroll_step(pointer_y: Pixels, top: Pixels, bottom: Pixels) -> Option<Pixels> {
    let overshoot = if pointer_y < top {
        -(top - pointer_y).as_f32()
    } else if pointer_y > bottom {
        (pointer_y - bottom).as_f32()
    } else {
        return None;
    };
    let mag = (overshoot.abs().clamp(4.0, 160.0) * 0.35).max(3.0);
    Some(px(if overshoot < 0.0 { -mag } else { mag }))
}

fn clamp_local_row_y(
    local_y: Pixels,
    row_y: Pixels,
    visual_lines: usize,
    line_height: Pixels,
) -> Pixels {
    let max_y = (line_height * visual_lines.max(1) as f32 - px(0.5)).max(px(0.0));
    (local_y - row_y).max(px(0.0)).min(max_y)
}

fn align_offset_x(align: gpui::TextAlign, wrap_width: Pixels, line_width: Pixels) -> Pixels {
    match align {
        gpui::TextAlign::Left => px(0.0),
        gpui::TextAlign::Center => (wrap_width - line_width) * 0.5,
        gpui::TextAlign::Right => wrap_width - line_width,
    }
}

fn visual_line_span(line: &WrappedLine, visual_ix: usize) -> (usize, usize, Pixels, Pixels) {
    let boundaries = line.wrap_boundaries();
    let (start_byte, start_x) = if visual_ix == 0 {
        (0, px(0.0))
    } else if let Some(b) = boundaries.get(visual_ix - 1) {
        let glyph = &line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix];
        (glyph.index, glyph.position.x)
    } else {
        (line.len(), line.unwrapped_layout.width)
    };
    let (end_byte, end_x) = if let Some(b) = boundaries.get(visual_ix) {
        let glyph = &line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix];
        (glyph.index, glyph.position.x)
    } else {
        (line.len(), line.unwrapped_layout.width)
    };
    (start_byte, end_byte, start_x, end_x)
}

fn caret_quad(
    lines: &[LaidLine],
    cursor: usize,
    appearance: &TextPaint,
    caret_color: gpui::Hsla,
    bounds: Bounds<Pixels>,
    wrap_width: Pixels,
    scroll_y: Pixels,
) -> Option<PaintQuad> {
    let (x, y) = caret_local(lines, cursor, appearance, wrap_width)?;
    Some(fill(
        Bounds {
            origin: point(bounds.origin.x + x, bounds.origin.y + y - scroll_y),
            size: size(px(1.5), appearance.line_height),
        },
        caret_color,
    ))
}

fn caret_local(
    lines: &[LaidLine],
    cursor: usize,
    appearance: &TextPaint,
    wrap_width: Pixels,
) -> Option<(Pixels, Pixels)> {
    if lines.is_empty() {
        let offset_x = align_offset_x(appearance.align, wrap_width, px(0.0));
        return Some((appearance.padding_x + offset_x, appearance.padding_y));
    }
    let row = lines
        .iter()
        .rev()
        .find(|row| row.byte_start <= cursor)
        .unwrap_or(&lines[0]);
    let local = row
        .line
        .position_for_index(
            cursor.saturating_sub(row.byte_start),
            appearance.line_height,
        )
        .unwrap_or(point(px(0.0), px(0.0)));
    let visual_ix = if appearance.line_height > px(0.0) {
        ((local.y / appearance.line_height).round() as usize).min(row.line.wrap_boundaries().len())
    } else {
        0
    };
    let (_, _, start_x, end_x) = visual_line_span(&row.line, visual_ix);
    let offset_x = align_offset_x(appearance.align, wrap_width, (end_x - start_x).max(px(0.0)));
    Some((appearance.padding_x + offset_x + local.x, row.y + local.y))
}

fn pill_quads(
    lines: &[LaidLine],
    inline_pills: &[InlinePill],
    appearance: &TextPaint,
    bounds: Bounds<Pixels>,
    wrap_width: Pixels,
    scroll_y: Pixels,
) -> Vec<PaintQuad> {
    if inline_pills.is_empty() {
        return Vec::new();
    }
    let mut quads = Vec::new();
    for pill in inline_pills {
        if pill.range.is_empty() {
            continue;
        }
        for row in lines {
            let visual_count = row.line.wrap_boundaries().len() + 1;
            for visual_ix in 0..visual_count {
                let (v_start, v_end, start_x, end_x) = visual_line_span(&row.line, visual_ix);
                let abs_start = row.byte_start + v_start;
                let abs_end = row.byte_start + v_end;
                let seg_start = pill.range.start.max(abs_start);
                let seg_end = pill.range.end.min(abs_end);
                if seg_start >= seg_end {
                    continue;
                }
                let x0 = row
                    .line
                    .unwrapped_layout
                    .x_for_index(seg_start - row.byte_start)
                    - start_x;
                let x1 = row
                    .line
                    .unwrapped_layout
                    .x_for_index(seg_end - row.byte_start)
                    - start_x;
                let offset_x =
                    align_offset_x(appearance.align, wrap_width, (end_x - start_x).max(px(0.0)));
                let top = bounds.origin.y
                    + row.y
                    + appearance.line_height * visual_ix as f32
                    - scroll_y
                    + px(1.0);
                let height = (appearance.line_height - px(2.0)).max(px(1.0));
                quads.push(
                    fill(
                        Bounds::from_corners(
                            point(bounds.origin.x + appearance.padding_x + offset_x + x0, top),
                            point(
                                bounds.origin.x + appearance.padding_x + offset_x + x1,
                                top + height,
                            ),
                        ),
                        pill.bg,
                    )
                    .corner_radii(gpui::Corners::all(px(5.0))),
                );
            }
        }
    }
    quads
}

fn selection_quads(
    lines: &[LaidLine],
    selected: &Range<usize>,
    appearance: &TextPaint,
    bounds: Bounds<Pixels>,
    wrap_width: Pixels,
    scroll_y: Pixels,
) -> Vec<PaintQuad> {
    if selected.is_empty() {
        return Vec::new();
    }
    let mut quads = Vec::new();
    for row in lines {
        let visual_count = row.line.wrap_boundaries().len() + 1;
        for visual_ix in 0..visual_count {
            let (v_start, v_end, start_x, end_x) = visual_line_span(&row.line, visual_ix);
            let abs_start = row.byte_start + v_start;
            let abs_end = row.byte_start + v_end;
            let seg_start = selected.start.max(abs_start);
            let seg_end = selected.end.min(abs_end);
            if seg_start >= seg_end {
                continue;
            }
            let x0 = row
                .line
                .unwrapped_layout
                .x_for_index(seg_start - row.byte_start)
                - start_x;
            let x1 = row
                .line
                .unwrapped_layout
                .x_for_index(seg_end - row.byte_start)
                - start_x;
            let offset_x =
                align_offset_x(appearance.align, wrap_width, (end_x - start_x).max(px(0.0)));
            let top =
                bounds.origin.y + row.y + appearance.line_height * visual_ix as f32 - scroll_y;
            quads.push(fill(
                Bounds::from_corners(
                    point(bounds.origin.x + appearance.padding_x + offset_x + x0, top),
                    point(
                        bounds.origin.x + appearance.padding_x + offset_x + x1,
                        top + appearance.line_height,
                    ),
                ),
                appearance.color.opacity(0.28),
            ));
        }
    }
    quads
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    fn finish_callback_reads_the_draft(
        cx: &mut gpui::TestAppContext,
        content: &str,
        single_line: bool,
        key: &str,
    ) {
        if single_line {
            cx.update(bind_text_keys);
        }
        let seen = Rc::new(RefCell::new(None));
        let flag = seen.clone();
        let expected = content.to_string();
        let content = expected.clone();
        let (session, cx) = cx.add_window_view(move |_window, cx| {
            let weak = cx.entity().downgrade();
            let flag = flag.clone();
            let mut session = TextSession::new(
                cx,
                content,
                false,
                |_range, _replacement, _window, _app| {},
                move |_window, app| {
                    let draft = weak
                        .upgrade()
                        .expect("session")
                        .read(app)
                        .content()
                        .to_string();
                    *flag.borrow_mut() = Some(draft);
                },
            );
            session.single_line = single_line;
            session.frame = Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(200.0), px(80.0)),
            };
            session
        });
        cx.update(|window, cx| {
            let focus = session.read(cx).focus_handle.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(seen.borrow().as_deref(), Some(expected.as_str()));
    }

    #[gpui::test]
    fn escape_while_editing_text_reports_the_draft(cx: &mut gpui::TestAppContext) {
        finish_callback_reads_the_draft(cx, "hello", false, "escape");
    }

    #[gpui::test]
    fn enter_on_a_single_line_field_reports_the_draft(cx: &mut gpui::TestAppContext) {
        finish_callback_reads_the_draft(cx, "title", true, "enter");
    }

    #[test]
    fn resolve_position_result_preserves_past_end_and_before_start_edges() {
        assert_eq!(resolve_position_result(Ok(3)), 3);
        assert_eq!(resolve_position_result(Err(12)), 12);
        assert_eq!(resolve_position_result(Err(0)), 0);
    }

    #[test]
    fn clamp_local_row_y_keeps_pointer_inside_visual_lines() {
        let lh = px(30.0);
        assert_eq!(clamp_local_row_y(px(-10.0), px(2.0), 2, lh), px(0.0));
        assert_eq!(clamp_local_row_y(px(20.0), px(2.0), 2, lh), px(18.0));
        assert_eq!(clamp_local_row_y(px(80.0), px(2.0), 2, lh), px(59.5));
    }

    #[test]
    fn align_offset_x_computes_left_center_and_right_offsets() {
        assert_eq!(
            align_offset_x(gpui::TextAlign::Left, px(120.0), px(40.0)),
            px(0.0)
        );
        assert_eq!(
            align_offset_x(gpui::TextAlign::Center, px(120.0), px(40.0)),
            px(40.0)
        );
        assert_eq!(
            align_offset_x(gpui::TextAlign::Right, px(120.0), px(40.0)),
            px(80.0)
        );
    }

    #[test]
    fn text_runs_combines_rich_spans_with_marked_ime_underline() {
        use crate::project::TextPaintSpan;
        use gpui::{FontStyle, FontWeight, hsla};

        let red = hsla(0.0, 1.0, 0.5, 1.0);
        let content = "hello สวัสดี";
        let thai_start = "hello ".len();
        let appearance = TextPaint {
            spans: vec![
                TextPaintSpan {
                    start: 0,
                    end: 5,
                    color: Some(red),
                    weight: Some(700.0),
                    italic: Some(true),
                    strikethrough: Some(true),
                },
                TextPaintSpan {
                    start: thai_start,
                    end: 999,
                    color: Some(red),
                    weight: None,
                    italic: None,
                    strikethrough: None,
                },
            ],
            ..TextPaint::default()
        };
        let marked = 2..thai_start;
        let runs = text_runs(content, Some(&marked), &[], &appearance);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), content.len());
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].len, 2);
        assert!(runs[0].underline.is_none());
        assert_eq!(runs[1].len, 3);
        assert_eq!(runs[1].color, red);
        assert_eq!(runs[1].font.weight, FontWeight(700.0));
        assert_eq!(runs[1].font.style, FontStyle::Italic);
        assert!(runs[1].underline.is_some());
        assert_eq!(runs[2].len, 1);
        assert_eq!(runs[2].color, appearance.color);
        assert!(runs[2].underline.is_some());
        assert_eq!(runs[3].len, content.len() - thai_start);
        assert_eq!(runs[3].color, red);
        assert!(runs[3].underline.is_none());
    }

    #[gpui::test]
    fn deferred_insert_text_from_owner_update_avoids_reentrant_lease_panic(
        cx: &mut gpui::TestAppContext,
    ) {
        struct Owner {
            doc: String,
            session: Option<Entity<TextSession>>,
        }

        impl Render for Owner {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let (owner, cx) = cx.add_window_view(|_window, cx| {
            let weak = cx.entity().downgrade();
            let session = cx.new(|cx| {
                TextSession::new(
                    cx,
                    "hi ".to_string(),
                    false,
                    move |range, replacement, _window, app| {
                        let replacement = replacement.to_string();
                        let _ = weak.update(app, |owner: &mut Owner, _| {
                            owner.doc.replace_range(range, &replacement);
                        });
                    },
                    |_window, _app| {},
                )
            });
            Owner {
                doc: "hi ".to_string(),
                session: Some(session),
            }
        });

        cx.update(|window, cx| {
            owner.update(cx, |this, cx| {
                let session = this.session.clone().unwrap();
                window.defer(cx, move |window, cx| {
                    session.update(cx, |session, cx| {
                        session.insert_text("🔥", window, cx);
                        session.focus_handle.focus(window, cx);
                    });
                });
            });
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();

        cx.update(|_window, cx| {
            let owner = owner.read(cx);
            assert_eq!(owner.doc, "hi 🔥");
            assert_eq!(owner.session.as_ref().unwrap().read(cx).content(), "hi 🔥");
        });
    }

    #[gpui::test]
    fn replace_and_mark_uses_utf16_selection_relative_to_new_text(cx: &mut gpui::TestAppContext) {
        let initial = "😀สวัสดี".to_string();
        let initial_len = initial.len();
        let (session, cx) = cx.add_window_view(move |_window, cx| {
            TextSession::new(
                cx,
                initial,
                false,
                |_range, _replacement, _window, _app| {},
                |_window, _app| {},
            )
        });

        cx.update(|window, cx| {
            session.update(cx, |s, cx| {
                // "a" (1 UTF-16 unit) + "🔥" (2 UTF-16 units) = 3 UTF-16 units, 5 UTF-8 bytes
                s.replace_and_mark_text_in_range(None, "a🔥", Some(1..3), window, cx);
                let content = s.content().to_string();
                let selected = s.selected_range();
                assert_eq!(content, "😀สวัสดีa🔥");
                assert!(content.is_char_boundary(selected.start));
                assert!(content.is_char_boundary(selected.end));
                assert_eq!(selected, (initial_len + 1)..(initial_len + 5));
                assert_eq!(&content[selected.clone()], "🔥");
                let _ = s.line_bounds(selected.end);
                let mut actual = None;
                let got = s.text_for_range(0..20, &mut actual, window, cx);
                assert_eq!(got.as_deref(), Some(content.as_str()));
            });
        });
    }

    #[gpui::test]
    fn inline_pills_are_atomic_shift_on_edit_and_style_text_runs(cx: &mut gpui::TestAppContext) {
        use gpui::{FontWeight, hsla};

        let bg = hsla(272.0 / 360.0, 0.78, 0.68, 1.0);
        let fg = hsla(0.0, 0.0, 1.0, 1.0);
        let (session, cx) = cx.add_window_view(|_window, cx| {
            TextSession::new(
                cx,
                "Fix ".to_string(),
                false,
                |_range, _replacement, _window, _app| {},
                |_window, _app| {},
            )
        });

        cx.update(|window, cx| {
            session.update(cx, |s, cx| {
                s.insert_inline_pill("k1".into(), "Card A", bg, fg, window, cx);
                assert_eq!(s.inline_pills().len(), 1);
                let pill_range = s.inline_pills()[0].range.clone();
                // Cursor sits after the trailing space added around the pill.
                let end_after_pill = pill_range.end;
                assert_eq!(s.previous_boundary(end_after_pill), pill_range.start);
                assert_eq!(s.next_boundary(pill_range.start), pill_range.end);
                assert_eq!(s.snap_offset_outside_pills(pill_range.start + 1), pill_range.start);

                // text_runs applies pill fg + medium weight inside pill range.
                let appearance = TextPaint::default();
                let runs = text_runs(s.content(), None, s.inline_pills(), &appearance);
                let pill_run = runs.iter().find(|r| r.color == fg).expect("pill run");
                assert_eq!(pill_run.font.weight, FontWeight(500.0));
                assert_eq!(pill_run.len, pill_range.end - pill_range.start);

                // Editing strictly before the pill shifts its range forward.
                s.splice(0..0, "Please ", None);
                assert_eq!(s.inline_pills().len(), 1);
                assert_eq!(
                    s.inline_pills()[0].range,
                    (pill_range.start + 7)..(pill_range.end + 7)
                );

                // Editing strictly inside the pill expands and removes the entire pill atomically.
                let mid = s.inline_pills()[0].range.start + 2;
                s.splice(mid..mid, "X", None);
                assert!(s.inline_pills().is_empty());
            });
        });
    }

    #[gpui::test]
    fn deferred_insert_inline_pill_from_owner_update_avoids_reentrant_lease_panic(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::hsla;

        struct Owner {
            doc: String,
            session: Option<Entity<TextSession>>,
        }

        impl Render for Owner {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let (owner, cx) = cx.add_window_view(|_window, cx| {
            let weak = cx.entity().downgrade();
            let session = cx.new(|cx| {
                TextSession::new(
                    cx,
                    "Pick".to_string(),
                    false,
                    move |range, replacement, _window, app| {
                        let replacement = replacement.to_string();
                        let _ = weak.update(app, |owner: &mut Owner, _| {
                            let mut start = range.start.min(owner.doc.len());
                            while start > 0 && !owner.doc.is_char_boundary(start) {
                                start -= 1;
                            }
                            let mut end = range.end.min(owner.doc.len()).max(start);
                            while end < owner.doc.len() && !owner.doc.is_char_boundary(end) {
                                end += 1;
                            }
                            owner.doc.replace_range(start..end, &replacement);
                        });
                    },
                    |_window, _app| {},
                )
            });
            Owner {
                doc: "Pick".to_string(),
                session: Some(session),
            }
        });

        cx.update(|window, cx| {
            owner.update(cx, |this, cx| {
                let session = this.session.clone().unwrap();
                let bg = hsla(272.0 / 360.0, 0.78, 0.66, 1.0);
                let fg = hsla(0.0, 0.0, 1.0, 1.0);
                window.defer(cx, move |window, cx| {
                    session.update(cx, |s, cx| {
                        s.insert_inline_pill("k1".into(), "Box 1", bg, fg, window, cx);
                        s.focus_handle.focus(window, cx);
                    });
                });
            });
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();

        cx.update(|_window, cx| {
            let owner = owner.read(cx);
            let session = owner.session.as_ref().unwrap().read(cx);
            assert_eq!(session.inline_pills().len(), 1);
            assert_eq!(session.inline_pills()[0].id, "k1");
            assert_eq!(owner.doc, session.content());
        });
    }

    #[test]
    fn wheel_scroll_does_not_snap_back_to_offscreen_caret() {
        let max_scroll = px(400.0);
        // Wheel scroll away from caret (caret at y=10, scrolled to y=200)
        let after_wheel = compute_next_scroll_y(
            px(200.0),
            max_scroll,
            false,
            Some(px(10.0)),
            px(20.0),
            px(10.0),
            px(120.0),
        );
        assert_eq!(after_wheel, px(200.0));

        // Explicit caret move pulls viewport back to caret
        let after_caret = compute_next_scroll_y(
            px(200.0),
            max_scroll,
            true,
            Some(px(10.0)),
            px(20.0),
            px(10.0),
            px(120.0),
        );
        assert_eq!(after_caret, px(0.0));

        // Clamping beyond max_scroll
        let clamped = compute_next_scroll_y(
            px(999.0),
            max_scroll,
            false,
            None,
            px(20.0),
            px(10.0),
            px(120.0),
        );
        assert_eq!(clamped, max_scroll);
    }

    #[test]
    fn drag_autoscroll_step_direction_and_bounds() {
        assert_eq!(drag_autoscroll_step(px(50.0), px(10.0), px(100.0)), None);
        let up = drag_autoscroll_step(px(-10.0), px(10.0), px(100.0)).unwrap();
        assert!(up < px(0.0), "expected negative scroll step above top, got {up:?}");
        let down = drag_autoscroll_step(px(140.0), px(10.0), px(100.0)).unwrap();
        assert!(down > px(0.0), "expected positive scroll step below bottom, got {down:?}");
    }

    #[gpui::test]
    fn drag_selecting_outside_bounds_continues_selection(cx: &mut gpui::TestAppContext) {
        let mut initial = String::new();
        for i in 0..20 {
            initial.push_str(&format!("line {i:02} content\n"));
        }
        let (session, cx) = cx.add_window_view(|_window, cx| {
            let mut s = TextSession::new(
                cx,
                initial,
                false,
                |_r, _t, _w, _cx| {},
                |_w, _cx| {},
            );
            s.frame = Bounds::new(point(px(20.0), px(40.0)), size(px(240.0), px(80.0)));
            s.appearance.line_height = px(20.0);
            s.appearance.padding_x = px(8.0);
            s.appearance.padding_y = px(6.0);
            s
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });

        // Press inside the text box
        cx.simulate_mouse_down(
            point(px(36.0), px(52.0)),
            MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let start_sel = cx.update(|_window, cx| session.read(cx).selected_range());
        assert!(start_sel.is_empty());

        // Drag far below the bottom edge (outside bounds: y = 40 + 80 = 120)
        cx.simulate_mouse_move(
            point(px(60.0), px(220.0)),
            MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_drag = cx.update(|_window, cx| {
            let s = session.read(cx);
            (s.is_selecting, s.selected_range())
        });
        assert!(after_drag.0, "expected is_selecting to remain true outside bounds");
        assert!(
            after_drag.1.end > start_sel.end,
            "expected selection to extend when dragging below box: start={start_sel:?}, after={:?}",
            after_drag.1
        );

        // Release outside the box
        cx.simulate_mouse_up(
            point(px(60.0), px(220.0)),
            MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let still_selecting = cx.update(|_window, cx| session.read(cx).is_selecting);
        assert!(!still_selecting, "expected MouseUp outside bounds to stop selecting");
    }
}
