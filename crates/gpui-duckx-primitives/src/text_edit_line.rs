//! Shared single-line text editing core for `TextInput` and `NumberInput`.
//!
//! Provides UTF-8-safe cursor/selection state (`LineEditSelection`), shaped-line
//! hit-testing (`LineLayoutCache`), and a custom GPUI `Element` (`EditableLine`)
//! supporting left/center alignment, horizontal scrolling, caret & selection
//! painting, masked bullet indexing, and window-level drag-selection tracking.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, DispatchPhase, Edges, Element, ElementId, Font,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, ShapedLine, SharedString, Style, TextAlign, TextRun, Window,
    point, px, quad, relative, size, transparent_black,
};

const MASK_BULLET: char = '•';
const CARET_WIDTH: f32 = 1.5;

/// Floors `idx.min(s.len())` to a valid UTF-8 character boundary.
pub(crate) fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut pos = idx.min(s.len());
    while pos > 0 && !s.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// Returns the byte offset of the previous UTF-8 scalar before `idx`, or `0`.
pub(crate) fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    s[..cur].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Returns the byte offset immediately after the UTF-8 scalar at `idx`, or `s.len()`.
pub(crate) fn next_char_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    s[cur..]
        .chars()
        .next()
        .map_or(s.len(), |c| cur + c.len_utf8())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Moves left by one word boundary from `idx`.
pub(crate) fn prev_word_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    if cur == 0 {
        return 0;
    }
    let mut iter = s[..cur].char_indices().rev();
    let mut pos = 0;
    let mut found_non_space = false;
    let mut target_word = false;

    for (i, ch) in iter.by_ref() {
        if !found_non_space {
            if ch.is_whitespace() {
                pos = i;
                continue;
            }
            found_non_space = true;
            target_word = is_word_char(ch);
            pos = i;
        } else if ch.is_whitespace() || is_word_char(ch) != target_word {
            return i + ch.len_utf8();
        } else {
            pos = i;
        }
    }
    pos
}

/// Moves right by one word boundary from `idx`.
pub(crate) fn next_word_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    if cur >= s.len() {
        return s.len();
    }
    let mut iter = s[cur..].char_indices();
    let mut found_non_space = false;
    let mut target_word = false;

    for (rel, ch) in iter.by_ref() {
        let abs = cur + rel;
        if !found_non_space {
            if ch.is_whitespace() {
                continue;
            }
            found_non_space = true;
            target_word = is_word_char(ch);
        } else if ch.is_whitespace() || is_word_char(ch) != target_word {
            return abs;
        }
    }
    s.len()
}

/// Selects the word (or punctuation/whitespace run) around byte index `idx`.
pub(crate) fn word_range_at(s: &str, idx: usize) -> Range<usize> {
    if s.is_empty() {
        return 0..0;
    }
    let cur = clamp_char_boundary(s, idx);
    let pivot = if cur < s.len() {
        cur
    } else {
        prev_char_boundary(s, cur)
    };
    let Some(ch) = s[pivot..].chars().next() else {
        return cur..cur;
    };
    let kind = if ch.is_whitespace() {
        0u8
    } else if is_word_char(ch) {
        1u8
    } else {
        2u8
    };
    let same_kind = |c: char| -> bool {
        if c.is_whitespace() {
            kind == 0
        } else if is_word_char(c) {
            kind == 1
        } else {
            kind == 2
        }
    };

    let mut start = pivot;
    for (i, c) in s[..pivot].char_indices().rev() {
        if same_kind(c) {
            start = i;
        } else {
            break;
        }
    }
    let mut end = pivot;
    for (rel, c) in s[pivot..].char_indices() {
        if same_kind(c) {
            end = pivot + rel + c.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

fn logical_to_display_byte(logical: &str, display: &str, masked: bool, byte_idx: usize) -> usize {
    let clamped = clamp_char_boundary(logical, byte_idx);
    if !masked {
        return clamped;
    }
    let char_count = logical[..clamped].chars().count();
    (char_count * MASK_BULLET.len_utf8()).min(display.len())
}

fn display_to_logical_byte(logical: &str, masked: bool, display_byte_idx: usize) -> usize {
    if !masked {
        return clamp_char_boundary(logical, display_byte_idx);
    }
    let bullet_len = MASK_BULLET.len_utf8();
    let char_index = display_byte_idx / bullet_len;
    logical
        .char_indices()
        .nth(char_index)
        .map_or(logical.len(), |(i, _)| i)
}

/// Cursor and selection state for a single-line editable text field.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LineEditSelection {
    pub range: Range<usize>,
    pub reversed: bool,
    pub is_selecting: bool,
    pub scroll_x: f32,
}

impl LineEditSelection {
    pub(crate) fn clamp(&mut self, text: &str) {
        let start = clamp_char_boundary(text, self.range.start);
        let end = clamp_char_boundary(text, self.range.end);
        self.range = if start <= end {
            start..end
        } else {
            end..start
        };
        if self.range.start == self.range.end {
            self.reversed = false;
        }
    }

    pub(crate) fn cursor(&self) -> usize {
        if self.reversed {
            self.range.start
        } else {
            self.range.end
        }
    }

    pub(crate) fn anchor(&self) -> usize {
        if self.reversed {
            self.range.end
        } else {
            self.range.start
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.range.start == self.range.end
    }

    pub(crate) fn select_all(&mut self, text: &str) {
        self.range = 0..text.len();
        self.reversed = false;
    }

    pub(crate) fn move_to(&mut self, offset: usize, text: &str) {
        let pos = clamp_char_boundary(text, offset);
        self.range = pos..pos;
        self.reversed = false;
    }

    pub(crate) fn select_to(&mut self, offset: usize, text: &str) {
        let target = clamp_char_boundary(text, offset);
        let anchor = clamp_char_boundary(text, self.anchor());
        if target < anchor {
            self.range = target..anchor;
            self.reversed = true;
        } else {
            self.range = anchor..target;
            self.reversed = false;
        }
    }

    pub(crate) fn select_range(&mut self, range: Range<usize>, text: &str) {
        let start = clamp_char_boundary(text, range.start);
        let end = clamp_char_boundary(text, range.end);
        if start <= end {
            self.range = start..end;
            self.reversed = false;
        } else {
            self.range = end..start;
            self.reversed = true;
        }
    }

    pub(crate) fn selected_text<'a>(&self, text: &'a str) -> &'a str {
        let start = clamp_char_boundary(text, self.range.start);
        let end = clamp_char_boundary(text, self.range.end);
        if start <= end {
            &text[start..end]
        } else {
            &text[end..start]
        }
    }

    /// Handles `left`, `right`, `home`, and `end` navigation keys with optional
    /// `shift` selection extension and `word` (Ctrl/Cmd) jump.
    pub(crate) fn handle_nav_key(&mut self, key: &str, shift: bool, word: bool, text: &str) -> bool {
        self.clamp(text);
        let cur = self.cursor();
        match key {
            "left" => {
                if shift {
                    let target = if word {
                        prev_word_boundary(text, cur)
                    } else {
                        prev_char_boundary(text, cur)
                    };
                    self.select_to(target, text);
                } else if !self.is_empty() {
                    self.move_to(self.range.start, text);
                } else {
                    let target = if word {
                        prev_word_boundary(text, cur)
                    } else {
                        prev_char_boundary(text, cur)
                    };
                    self.move_to(target, text);
                }
                true
            }
            "right" => {
                if shift {
                    let target = if word {
                        next_word_boundary(text, cur)
                    } else {
                        next_char_boundary(text, cur)
                    };
                    self.select_to(target, text);
                } else if !self.is_empty() {
                    self.move_to(self.range.end, text);
                } else {
                    let target = if word {
                        next_word_boundary(text, cur)
                    } else {
                        next_char_boundary(text, cur)
                    };
                    self.move_to(target, text);
                }
                true
            }
            "home" => {
                if shift {
                    self.select_to(0, text);
                } else {
                    self.move_to(0, text);
                }
                true
            }
            "end" => {
                if shift {
                    self.select_to(text.len(), text);
                } else {
                    self.move_to(text.len(), text);
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn replace_selection(&mut self, text: &str, replacement: &str) -> String {
        self.clamp(text);
        let start = self.range.start;
        let end = self.range.end;
        let mut next = String::with_capacity(text.len() - (end - start) + replacement.len());
        next.push_str(&text[..start]);
        next.push_str(replacement);
        next.push_str(&text[end..]);
        let next_pos = start + replacement.len();
        self.range = next_pos..next_pos;
        self.reversed = false;
        next
    }

    pub(crate) fn delete_backward(&mut self, text: &str, word: bool) -> Option<String> {
        self.clamp(text);
        if !self.is_empty() {
            return Some(self.replace_selection(text, ""));
        }
        let cur = self.cursor();
        if cur == 0 {
            return None;
        }
        let start = if word {
            prev_word_boundary(text, cur)
        } else {
            prev_char_boundary(text, cur)
        };
        let mut next = String::with_capacity(text.len() - (cur - start));
        next.push_str(&text[..start]);
        next.push_str(&text[cur..]);
        self.range = start..start;
        self.reversed = false;
        Some(next)
    }

    pub(crate) fn delete_forward(&mut self, text: &str, word: bool) -> Option<String> {
        self.clamp(text);
        if !self.is_empty() {
            return Some(self.replace_selection(text, ""));
        }
        let cur = self.cursor();
        if cur >= text.len() {
            return None;
        }
        let end = if word {
            next_word_boundary(text, cur)
        } else {
            next_char_boundary(text, cur)
        };
        let mut next = String::with_capacity(text.len() - (end - cur));
        next.push_str(&text[..cur]);
        next.push_str(&text[end..]);
        self.range = cur..cur;
        self.reversed = false;
        Some(next)
    }
}

/// Cached shaped-line layout used to map mouse X positions back to byte indices.
#[derive(Default)]
pub(crate) struct LineLayoutCache {
    pub text_origin_x: Pixels,
    pub shaped: Option<ShapedLine>,
}

impl LineLayoutCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn hit_test_x(&self, window_x: Pixels, logical: &str, masked: bool) -> usize {
        if logical.is_empty() {
            return 0;
        }
        let Some(ref shaped) = self.shaped else {
            return logical.len();
        };
        let local_x = (window_x - self.text_origin_x).max(px(0.0));
        let disp_idx = shaped.closest_index_for_x(local_x);
        display_to_logical_byte(logical, masked, disp_idx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineAlign {
    Left,
    Center,
}

pub(crate) type SelectIndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub(crate) type EndSelectCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type ScrollChangeCallback = Rc<dyn Fn(f32, &mut App)>;

pub(crate) struct LineDragHandler {
    pub is_selecting: Rc<dyn Fn(&App) -> bool>,
    pub on_select_index: SelectIndexCallback,
    pub on_end_select: EndSelectCallback,
}

/// Custom single-line text element that shapes, scrolls, hit-tests, and paints
/// text together with its selection highlight and caret.
pub(crate) struct EditableLine {
    pub logical: SharedString,
    pub display: SharedString,
    pub placeholder: SharedString,
    pub masked: bool,
    pub font: Font,
    pub font_size: Pixels,
    pub text_color: Hsla,
    pub placeholder_color: Hsla,
    pub selection_bg: Hsla,
    pub selection_radius: Pixels,
    pub caret_color: Hsla,
    pub caret_height: Pixels,
    pub align: LineAlign,
    pub focused: bool,
    pub selection: LineEditSelection,
    pub layout_cache: Rc<RefCell<LineLayoutCache>>,
    pub on_scroll_change: Option<ScrollChangeCallback>,
    pub drag_handler: Option<LineDragHandler>,
}

pub(crate) struct EditableLinePrepaint {
    shaped: Option<ShapedLine>,
    placeholder_shaped: Option<ShapedLine>,
    text_origin_x: Pixels,
    scroll_x: f32,
    selection_quad: Option<PaintQuad>,
    caret_quad: Option<PaintQuad>,
}

fn sanitize_single_line_for_shape(s: &SharedString) -> SharedString {
    if s.bytes().any(|b| b == b'\n' || b == b'\r') {
        let cleaned: String = s
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        SharedString::from(cleaned)
    } else {
        s.clone()
    }
}

impl Element for EditableLine {
    type RequestLayoutState = ();
    type PrepaintState = EditableLinePrepaint;

    fn id(&self) -> Option<ElementId> {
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
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let shaped = if !self.display.is_empty() {
            let safe_display = sanitize_single_line_for_shape(&self.display);
            let run = TextRun {
                len: safe_display.len(),
                font: self.font.clone(),
                color: self.text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(
                window
                    .text_system()
                    .shape_line(safe_display, self.font_size, &[run], None),
            )
        } else {
            None
        };

        let placeholder_shaped = if shaped.is_none() && !self.placeholder.is_empty() {
            let safe_placeholder = sanitize_single_line_for_shape(&self.placeholder);
            let run = TextRun {
                len: safe_placeholder.len(),
                font: self.font.clone(),
                color: self.placeholder_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(window.text_system().shape_line(
                safe_placeholder,
                self.font_size,
                &[run],
                None,
            ))
        } else {
            None
        };

        let viewport_w = bounds.size.width.as_f32().max(1.0);
        let text_w = shaped.as_ref().map_or(0.0, |s| s.width.as_f32());
        let cursor_logical = self.selection.cursor();
        let cursor_x = shaped.as_ref().map_or(0.0, |s| {
            let disp = logical_to_display_byte(&self.logical, &self.display, self.masked, cursor_logical);
            s.x_for_index(disp).as_f32()
        });

        let (scroll_x, text_origin_x) = if self.align == LineAlign::Center && text_w + CARET_WIDTH <= viewport_w {
            let origin = bounds.origin.x + px((viewport_w - text_w) * 0.5);
            (0.0, origin)
        } else if !self.focused {
            (0.0, bounds.origin.x)
        } else {
            let max_scroll = (text_w + CARET_WIDTH - viewport_w).max(0.0);
            let mut next_scroll = self.selection.scroll_x.clamp(0.0, max_scroll);
            if cursor_x < next_scroll {
                next_scroll = cursor_x.max(0.0);
            } else if cursor_x + CARET_WIDTH > next_scroll + viewport_w {
                next_scroll = (cursor_x + CARET_WIDTH - viewport_w).min(max_scroll);
            }
            (next_scroll, bounds.origin.x - px(next_scroll))
        };

        let caret_h = self.caret_height.min(bounds.size.height);
        let caret_y = bounds.origin.y + (bounds.size.height - caret_h) * 0.5;

        let selection_quad = if self.focused && !self.selection.is_empty() {
            shaped.as_ref().and_then(|s| {
                let start_disp = logical_to_display_byte(
                    &self.logical,
                    &self.display,
                    self.masked,
                    self.selection.range.start,
                );
                let end_disp = logical_to_display_byte(
                    &self.logical,
                    &self.display,
                    self.masked,
                    self.selection.range.end,
                );
                let x0 = text_origin_x + s.x_for_index(start_disp);
                let x1 = text_origin_x + s.x_for_index(end_disp);
                let w = (x1 - x0).max(px(0.0));
                (w > px(0.0)).then(|| {
                    quad(
                        Bounds {
                            origin: point(x0, caret_y),
                            size: size(w, caret_h),
                        },
                        self.selection_radius,
                        self.selection_bg,
                        Edges::default(),
                        transparent_black(),
                        BorderStyle::default(),
                    )
                })
            })
        } else {
            None
        };

        let caret_quad = if self.focused && self.selection.is_empty() {
            let max_caret_x =
                (bounds.origin.x + bounds.size.width - px(CARET_WIDTH)).max(bounds.origin.x);
            let raw_x = if shaped.is_none() && self.align == LineAlign::Center {
                bounds.origin.x + px((viewport_w - CARET_WIDTH) * 0.5)
            } else {
                text_origin_x + px(cursor_x)
            };
            let caret_x = raw_x.max(bounds.origin.x).min(max_caret_x);
            Some(quad(
                Bounds {
                    origin: point(caret_x, caret_y),
                    size: size(px(CARET_WIDTH), caret_h),
                },
                px(0.0),
                self.caret_color,
                Edges::default(),
                transparent_black(),
                BorderStyle::default(),
            ))
        } else {
            None
        };

        EditableLinePrepaint {
            shaped,
            placeholder_shaped,
            text_origin_x,
            scroll_x,
            selection_quad,
            caret_quad,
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
        if (prepaint.scroll_x - self.selection.scroll_x).abs() > 0.01
            && let Some(ref on_scroll) = self.on_scroll_change
        {
            on_scroll(prepaint.scroll_x, cx);
        }

        let text_origin_x = prepaint.text_origin_x;
        let line_height = bounds.size.height;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(sel_quad) = prepaint.selection_quad.take() {
                window.paint_quad(sel_quad);
            }
            if let Some(ref shaped) = prepaint.shaped {
                let _ = shaped.paint(
                    point(text_origin_x, bounds.origin.y),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            } else if let Some(ref ph) = prepaint.placeholder_shaped {
                let _ = ph.paint(
                    point(bounds.origin.x, bounds.origin.y),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if let Some(caret) = prepaint.caret_quad.take() {
                window.paint_quad(caret);
            }
        });

        {
            let mut cache = self.layout_cache.borrow_mut();
            cache.text_origin_x = text_origin_x;
            cache.shaped = prepaint.shaped.take();
        }

        if let Some(handler) = self.drag_handler.take() {
            let cache = self.layout_cache.clone();
            let logical = self.logical.clone();
            let masked = self.masked;
            let is_selecting_move = handler.is_selecting.clone();
            let on_select = handler.on_select_index;
            let on_end_move = handler.on_end_select.clone();
            window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if !(is_selecting_move)(cx) {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    (on_end_move)(window, cx);
                    return;
                }
                cx.stop_propagation();
                let idx = cache.borrow().hit_test_x(ev.position.x, &logical, masked);
                (on_select)(idx, window, cx);
            });

            let is_selecting_up = handler.is_selecting;
            let on_end_up = handler.on_end_select;
            window.on_mouse_event::<MouseUpEvent>(move |_ev, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if (is_selecting_up)(cx) {
                    (on_end_up)(window, cx);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_single_line_for_shape;
    use gpui::SharedString;

    #[test]
    fn sanitize_single_line_replaces_newlines_and_preserves_utf8_len() {
        let single = SharedString::from("สวัสดี Duckx");
        assert_eq!(sanitize_single_line_for_shape(&single), single);

        let multi = SharedString::from("line1\r\nสวัสดี\nline3\r");
        let sanitized = sanitize_single_line_for_shape(&multi);
        assert!(!sanitized.contains('\n'));
        assert!(!sanitized.contains('\r'));
        assert_eq!(sanitized.len(), multi.len());
        assert_eq!(sanitized.as_ref(), "line1  สวัสดี line3 ");
    }
}
