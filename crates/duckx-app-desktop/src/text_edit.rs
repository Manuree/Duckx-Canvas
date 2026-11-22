//! In-place text editor for one canvas text object.
//!
//! The document stores the string. This view owns the caret, the selection,
//! and the IME marked range, then reports the resulting string upward.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId, IntoElement,
    KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, ParentElement, Pixels, Point, Style, TextRun, UTF16Selection, UnderlineStyle,
    Window, WrappedLine, actions, div, fill, point, px, relative, size,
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
        Newline,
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
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Newline, context),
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

pub struct TextSession {
    pub focus_handle: FocusHandle,
    content: gpui::SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    on_change: Rc<dyn Fn(&str, &mut App)>,
    on_finish: Rc<dyn Fn(&mut Window, &mut App)>,
    pub frame: Bounds<Pixels>,
    pub appearance: TextPaint,
    laid: Vec<LaidLine>,
    last_bounds: Option<Bounds<Pixels>>,
}

impl TextSession {
    pub fn new(
        cx: &mut Context<Self>,
        content: String,
        select_all: bool,
        on_change: impl Fn(&str, &mut App) + 'static,
        on_finish: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let len = content.len();
        Self {
            focus_handle: cx.focus_handle(),
            content: content.into(),
            selected_range: if select_all { 0..len } else { len..len },
            selection_reversed: false,
            marked_range: None,
            is_selecting: false,
            on_change: Rc::new(on_change),
            on_finish: Rc::new(on_finish),
            frame: Bounds::default(),
            appearance: TextPaint::default(),
            laid: Vec::new(),
            last_bounds: None,
        }
    }

    fn emit(&self, cx: &mut App) {
        (self.on_change)(self.content.as_ref(), cx);
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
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
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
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
        self.move_vertical(-1.0, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1.0, cx);
    }

    fn move_vertical(&mut self, rows: f32, cx: &mut Context<Self>) {
        let Some(local) = self.local_point(self.cursor_offset()) else {
            let bounds = self.line_bounds(self.cursor_offset());
            let target = if rows < 0.0 {
                self.previous_boundary(bounds.start.saturating_sub(1))
            } else {
                self.next_boundary(bounds.end)
            };
            self.move_to(target, cx);
            return;
        };
        let next = point(
            local.x,
            local.y + px(self.appearance.line_height.as_f32() * rows),
        );
        self.move_to(self.index_for_local(next), cx);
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
        self.replace_text_in_range(None, "\n", window, cx);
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

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.is_selecting = true;
        let index = self.index_for_window(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_window(event.position), cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let chord = mods.control || mods.platform;
        if key == "escape" && !chord && !mods.alt {
            cx.stop_propagation();
            (self.on_finish)(window, cx);
            return;
        }
        if chord && matches!(key, "z" | "y" | "s" | "o" | "0") {
            return;
        }
        cx.stop_propagation();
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

    fn index_for_local(&self, local: Point<Pixels>) -> usize {
        if self.laid.is_empty() {
            return 0;
        }
        let mut chosen = self.laid.len() - 1;
        for (index, row) in self.laid.iter().enumerate() {
            let rows = row.line.wrap_boundaries.len() as f32 + 1.0;
            if local.y < row.y + self.appearance.line_height * rows {
                chosen = index;
                break;
            }
        }
        let row = &self.laid[chosen];
        let inside = point(local.x - self.appearance.padding_x, local.y - row.y);
        let index = row
            .line
            .closest_index_for_position(inside, self.appearance.line_height)
            .unwrap_or(0);
        (row.byte_start + index).min(self.content.len())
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
        Some(point(self.appearance.padding_x + local.x, row.y + local.y))
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.splice(range, new_text, None);
        cx.notify();
        self.emit(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.splice(range, new_text, new_selected_range_utf16);
        cx.notify();
        self.emit(cx);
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
            point(bounds.origin.x + start.x, bounds.origin.y + start.y),
            point(
                bounds.origin.x + end.x.max(start.x + px(1.0)),
                bounds.origin.y + start.y + self.appearance.line_height,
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
    ) {
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len()).max(start);
        let mut next = String::with_capacity(self.content.len() - (end - start) + new_text.len());
        next.push_str(&self.content[..start]);
        next.push_str(new_text);
        next.push_str(&self.content[end..]);
        self.content = next.into();
        if new_text.is_empty() {
            self.marked_range = None;
        } else if new_selected_utf16.is_some() {
            self.marked_range = Some(start..start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .map(|range| start + range.start..start + range.end)
            .unwrap_or(start + new_text.len()..start + new_text.len());
        self.selection_reversed = false;
    }
}

struct TextSurface {
    session: Entity<TextSession>,
}

struct SurfacePrepaint {
    lines: Vec<LaidLine>,
    caret: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

impl IntoElement for TextSurface {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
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
        let cursor = session.cursor_offset();

        let runs = text_runs(&content, marked.as_ref(), &appearance);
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

        let selection = selection_quads(&lines, &selected, &appearance, bounds);
        let caret = if selected.is_empty() {
            caret_quad(&lines, cursor, &appearance, bounds)
        } else {
            None
        };
        SurfacePrepaint {
            lines,
            caret,
            selection,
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
        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }
        let x = bounds.origin.x + appearance.padding_x;
        for row in &prepaint.lines {
            let origin = point(x, bounds.origin.y + row.y);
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
        self.session.update(cx, |session, _| {
            session.laid = lines;
            session.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextSession {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame;
        div()
            .id("canvas-text-editor")
            .absolute()
            .left(frame.origin.x)
            .top(frame.origin.y)
            .w(frame.size.width)
            .h(frame.size.height.max(px(1.0)))
            .overflow_hidden()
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
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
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

fn text_runs(content: &str, marked: Option<&Range<usize>>, appearance: &TextPaint) -> Vec<TextRun> {
    let Some(marked) = marked else {
        return vec![appearance.run(content.len())];
    };
    let start = marked.start.min(content.len());
    let end = marked.end.min(content.len()).max(start);
    let mut runs = Vec::new();
    if start > 0 {
        runs.push(appearance.run(start));
    }
    if end > start {
        let mut marked_run = appearance.run(end - start);
        marked_run.underline = Some(UnderlineStyle {
            color: Some(appearance.color),
            thickness: px(1.0),
            wavy: false,
        });
        runs.push(marked_run);
    }
    if content.len() > end {
        runs.push(appearance.run(content.len() - end));
    }
    if runs.is_empty() {
        runs.push(appearance.run(0));
    }
    runs
}

fn caret_quad(
    lines: &[LaidLine],
    cursor: usize,
    appearance: &TextPaint,
    bounds: Bounds<Pixels>,
) -> Option<PaintQuad> {
    let (x, y) = caret_local(lines, cursor, appearance)?;
    Some(fill(
        Bounds {
            origin: point(bounds.origin.x + x, bounds.origin.y + y),
            size: size(px(1.5), appearance.line_height),
        },
        appearance.color,
    ))
}

fn caret_local(
    lines: &[LaidLine],
    cursor: usize,
    appearance: &TextPaint,
) -> Option<(Pixels, Pixels)> {
    if lines.is_empty() {
        return Some((appearance.padding_x, appearance.padding_y));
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
    Some((appearance.padding_x + local.x, row.y + local.y))
}

fn selection_quads(
    lines: &[LaidLine],
    selected: &Range<usize>,
    appearance: &TextPaint,
    bounds: Bounds<Pixels>,
) -> Vec<PaintQuad> {
    if selected.is_empty() {
        return Vec::new();
    }
    let mut quads = Vec::new();
    for row in lines {
        let row_end = row.byte_start + row.line.len();
        let start = selected.start.max(row.byte_start);
        let end = selected.end.min(row_end);
        if start >= end {
            continue;
        }
        let start_pt = row
            .line
            .position_for_index(start - row.byte_start, appearance.line_height);
        let end_pt = row
            .line
            .position_for_index(end - row.byte_start, appearance.line_height);
        let (Some(start_pt), Some(end_pt)) = (start_pt, end_pt) else {
            continue;
        };
        quads.push(fill(
            Bounds::from_corners(
                point(
                    bounds.origin.x + appearance.padding_x + start_pt.x,
                    bounds.origin.y + row.y + start_pt.y,
                ),
                point(
                    bounds.origin.x + appearance.padding_x + end_pt.x,
                    bounds.origin.y + row.y + start_pt.y + appearance.line_height,
                ),
            ),
            appearance.color.opacity(0.28),
        ));
    }
    quads
}
