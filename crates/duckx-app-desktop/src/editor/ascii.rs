//! ASCII Artboard edit mode, drawing tools, keyboard handling, and character picker modal.

use gpui_duckx::Column;

use super::*;

impl Editor {
    pub(crate) fn active_ascii_id(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::AsciiArtboard(_))
        )
        .then_some(id)
    }

    pub(crate) fn edit_active_ascii(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut AsciiArtboard),
    ) {
        let Some(id) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            return;
        };
        mutate(&mut ascii);
        let _ = self.session.exec(SetAsciiArtboard {
            id,
            ascii,
            coalesce: false,
        });
        cx.notify();
    }

    /// Applies a style edit to every selected artboard when the selection is only artboards.
    pub(crate) fn edit_selected_ascii(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut AsciiArtboard),
    ) {
        let Some(ids) =
            self.uniform_selected_ids(|payload| matches!(payload, Payload::AsciiArtboard(_)))
        else {
            self.edit_active_ascii(cx, mutate);
            return;
        };
        if ids.len() <= 1 {
            self.edit_active_ascii(cx, mutate);
            return;
        }
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::AsciiArtboard(mut ascii)) =
                self.session.document().object_payload(id)
            else {
                continue;
            };
            let before = ascii.clone();
            mutate(&mut ascii);
            if ascii != before {
                updates.push((id, Payload::AsciiArtboard(ascii)));
            }
        }
        self.commit_style_updates(updates, coalesce, cx);
    }

    pub(crate) fn copy_active_ascii(&mut self, terminal: bool, cx: &mut Context<Self>) {
        let Some(id) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        let text = if terminal {
            ascii.copy_text_terminal()
        } else {
            ascii.copy_text_raw()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(
            SnackbarKind::Info,
            if terminal {
                "Copied PowerShell snippet to clipboard"
            } else {
                "Ascii Artboard copied to clipboard"
            },
            cx,
        );
    }

    pub(crate) fn clear_active_ascii(&mut self, cx: &mut Context<Self>) {
        self.ascii.selection = None;
        self.edit_active_ascii(cx, |ascii| {
            let (w, h) = (ascii.grid_width, ascii.grid_height);
            if w > 0 && h > 0 {
                ascii.clear_region((0, 0), (w - 1, h - 1));
            }
        });
    }

    pub(crate) fn enter_ascii_edit_mode(&mut self, id: ObjectId) {
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::AsciiArtboard(_))
        ) {
            return;
        }
        self.exit_path_edit();
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditAscii);
        self.session.set_tool(ToolKind::Select);
        self.drag = None;
        self.ascii.hover_cell = None;
        self.ascii.selection = None;
        self.ascii.text_cursor = None;
        self.ascii.style_popover_open = false;
    }

    pub(crate) fn exit_ascii_edit_mode(&mut self) {
        if self.session.context().mode() == EditorMode::EditAscii {
            self.session.set_mode(EditorMode::Object);
        }
        self.ascii.hover_cell = None;
        self.ascii.selection = None;
        self.ascii.text_cursor = None;
        self.ascii.style_popover_open = false;
        self.ascii.char_picker_open = false;
        if matches!(
            self.drag,
            Some(Drag::AsciiEdit(_)) | Some(Drag::AsciiPan { .. })
        ) {
            self.drag = None;
        }
    }

    pub(super) fn begin_ascii_title_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = ascii.title.to_string();
        self.exit_ascii_edit_mode();
        self.start_inline_session(
            super::inline_edit::InlineEditSpec {
                id,
                target: EditTarget::AsciiTitle(id),
                content,
                select_all: true,
                single_line: true,
                tab_inserts_spaces: false,
                cancel_reverts: true,
            },
            |_, _, _, _, cx| cx.notify(),
            window,
            cx,
        );
    }

    pub(super) fn sync_ascii_metrics(&mut self, window: &mut Window) {
        if matches!(self.drag, Some(Drag::AsciiEdit(_))) {
            return;
        }
        self.session
            .sync_all_ascii_metrics(&mut GpuiTextMeasurer(window));
    }

    pub(super) fn ascii_preview_apply(
        tool: AsciiEditTool,
        style: AsciiBoxStyle,
        ascii: &mut AsciiArtboard,
        start: (usize, usize),
        cur: (usize, usize),
    ) {
        match tool {
            AsciiEditTool::Line => draw_line_styled(
                ascii,
                start.0,
                start.1,
                cur.0,
                cur.1,
                ascii.primary_char,
                style,
            ),
            AsciiEditTool::Rect => draw_rect(ascii, start.0, start.1, cur.0, cur.1, style),
            AsciiEditTool::FillRect => draw_filled_rect(
                ascii,
                start.0,
                start.1,
                cur.0,
                cur.1,
                ascii.primary_char,
                style,
            ),
            AsciiEditTool::Table => draw_table_template(ascii, cur.0, cur.1, style),
            AsciiEditTool::Tree => draw_tree_template(ascii, cur.0, cur.1, style),
            _ => {}
        }
    }

    pub(super) fn handle_ascii_edit_mouse_down(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ascii.tool == AsciiEditTool::Pan {
            self.drag = Some(Drag::AsciiPan {
                last_screen: Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32()),
            });
            self.ensure_drag_poll(window, cx);
            cx.notify();
            return;
        }
        let Some(id) = self.active_ascii_id() else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };
        let Some(layout) = ascii_artboard_layout_for(&self.session, id, &ascii) else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };
        match layout.hit_test(pointer.position) {
            None => {
                self.exit_ascii_edit_mode();
                self.begin_select(pointer, window, cx);
            }
            Some(AsciiHitZone::Header) => {
                self.ascii.style_popover_open = false;
                if pointer.click_count >= 2 {
                    self.begin_ascii_title_edit(id, window, cx);
                } else {
                    self.focus.focus(window, cx);
                    cx.notify();
                }
            }
            Some(AsciiHitZone::GridCell(gx, gy)) => {
                self.ascii.style_popover_open = false;
                self.focus.focus(window, cx);
                match self.ascii.tool {
                    AsciiEditTool::Pen => {
                        if !self
                            .session
                            .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                            .is_done()
                        {
                            return;
                        }
                        let ch = ascii.primary_char;
                        pen_stamp(&mut ascii, gx, gy, ch);
                        let _ = self
                            .session
                            .modal_update_payload(Payload::AsciiArtboard(ascii));
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                            id,
                            kind: AsciiEditDragKind::Pen {
                                last_cell: (gx, gy),
                            },
                        }));
                        self.ensure_drag_poll(window, cx);
                    }
                    AsciiEditTool::Eraser => {
                        if !self
                            .session
                            .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                            .is_done()
                        {
                            return;
                        }
                        erase(&mut ascii, gx, gy);
                        let _ = self
                            .session
                            .modal_update_payload(Payload::AsciiArtboard(ascii));
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                            id,
                            kind: AsciiEditDragKind::Eraser {
                                last_cell: (gx, gy),
                            },
                        }));
                        self.ensure_drag_poll(window, cx);
                    }
                    AsciiEditTool::Eyedropper => {
                        let picked = pick(&ascii, gx, gy);
                        if picked != ' ' {
                            ascii.set_primary_char(picked);
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: false,
                            });
                            self.ascii.tool = AsciiEditTool::Pen;
                        }
                    }
                    AsciiEditTool::Bucket => {
                        let fill_char = ascii.primary_char;
                        if ascii.char_at(gx, gy) != fill_char {
                            flood_fill(&mut ascii, gx, gy, fill_char);
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: false,
                            });
                        }
                    }
                    tool @ (AsciiEditTool::Line
                    | AsciiEditTool::Rect
                    | AsciiEditTool::FillRect
                    | AsciiEditTool::Table
                    | AsciiEditTool::Tree) => {
                        if !self
                            .session
                            .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                            .is_done()
                        {
                            return;
                        }
                        Self::ascii_preview_apply(
                            tool,
                            self.ascii.box_style,
                            &mut ascii,
                            (gx, gy),
                            (gx, gy),
                        );
                        let _ = self
                            .session
                            .modal_update_payload(Payload::AsciiArtboard(ascii));
                        let kind = match tool {
                            AsciiEditTool::Line => AsciiEditDragKind::Line { start: (gx, gy) },
                            AsciiEditTool::Rect => AsciiEditDragKind::Rect { start: (gx, gy) },
                            AsciiEditTool::FillRect => {
                                AsciiEditDragKind::FillRect { start: (gx, gy) }
                            }
                            AsciiEditTool::Table => AsciiEditDragKind::Table { start: (gx, gy) },
                            _ => AsciiEditDragKind::Tree { start: (gx, gy) },
                        };
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag { id, kind }));
                        self.ensure_drag_poll(window, cx);
                    }
                    AsciiEditTool::Text => {
                        self.ascii.selection = None;
                        self.ascii.text_cursor = Some((id, gx, gy, gx));
                    }
                    AsciiEditTool::Select => {
                        self.ascii.text_cursor = None;
                        if let Some((sid, s0, s1)) = self.ascii.selection
                            && sid == id
                        {
                            let min_x = s0.0.min(s1.0);
                            let max_x = s0.0.max(s1.0);
                            let min_y = s0.1.min(s1.1);
                            let max_y = s0.1.max(s1.1);
                            if gx >= min_x && gx <= max_x && gy >= min_y && gy <= max_y {
                                if !self
                                    .session
                                    .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                                    .is_done()
                                {
                                    return;
                                }
                                self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                                    id,
                                    kind: AsciiEditDragKind::MoveSelection {
                                        src_min: (min_x, min_y),
                                        src_max: (max_x, max_y),
                                        grab_offset: (
                                            gx as isize - min_x as isize,
                                            gy as isize - min_y as isize,
                                        ),
                                    },
                                }));
                                self.ensure_drag_poll(window, cx);
                                cx.notify();
                                return;
                            }
                        }
                        self.ascii.selection = Some((id, (gx, gy), (gx, gy)));
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                            id,
                            kind: AsciiEditDragKind::Marquee { start: (gx, gy) },
                        }));
                        self.ensure_drag_poll(window, cx);
                    }
                    AsciiEditTool::Pan => {}
                }
                cx.notify();
            }
        }
    }

    pub(super) fn update_ascii_edit_drag(&mut self, screen: Vec2) {
        let Some(Drag::AsciiEdit(mut drag)) = self.drag.take() else {
            return;
        };
        let baseline = match self.session.modal_payload_baseline() {
            Some((id, Payload::AsciiArtboard(ascii))) if id == drag.id => ascii.clone(),
            _ => {
                let Some(Payload::AsciiArtboard(ascii)) =
                    self.session.document().object_payload(drag.id)
                else {
                    self.drag = Some(Drag::AsciiEdit(drag));
                    return;
                };
                ascii
            }
        };
        let Some(layout) = ascii_artboard_layout_for(&self.session, drag.id, &baseline) else {
            self.drag = Some(Drag::AsciiEdit(drag));
            return;
        };
        let pt = point(px(screen.x), px(screen.y));
        let Some(cur) = layout.cell_clamped(pt) else {
            self.drag = Some(Drag::AsciiEdit(drag));
            return;
        };
        self.ascii.hover_cell = Some((drag.id, cur));
        let style = self.ascii.box_style;
        match &mut drag.kind {
            AsciiEditDragKind::Pen { last_cell } => {
                if cur != *last_cell
                    && let Some(Payload::AsciiArtboard(mut ascii)) =
                        self.session.document().object_payload(drag.id)
                {
                    let ch = ascii.primary_char;
                    pen_stroke(&mut ascii, last_cell.0, last_cell.1, cur.0, cur.1, ch);
                    let _ = self
                        .session
                        .modal_update_payload(Payload::AsciiArtboard(ascii));
                    *last_cell = cur;
                }
            }
            AsciiEditDragKind::Eraser { last_cell } => {
                if cur != *last_cell
                    && let Some(Payload::AsciiArtboard(mut ascii)) =
                        self.session.document().object_payload(drag.id)
                {
                    erase_stroke(&mut ascii, last_cell.0, last_cell.1, cur.0, cur.1);
                    let _ = self
                        .session
                        .modal_update_payload(Payload::AsciiArtboard(ascii));
                    *last_cell = cur;
                }
            }
            AsciiEditDragKind::Line { start } => {
                let mut preview = baseline.clone();
                Self::ascii_preview_apply(AsciiEditTool::Line, style, &mut preview, *start, cur);
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::Rect { start } => {
                let mut preview = baseline.clone();
                Self::ascii_preview_apply(AsciiEditTool::Rect, style, &mut preview, *start, cur);
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::FillRect { start } => {
                let mut preview = baseline.clone();
                Self::ascii_preview_apply(
                    AsciiEditTool::FillRect,
                    style,
                    &mut preview,
                    *start,
                    cur,
                );
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::Table { start } => {
                let mut preview = baseline.clone();
                Self::ascii_preview_apply(AsciiEditTool::Table, style, &mut preview, *start, cur);
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::Tree { start } => {
                let mut preview = baseline.clone();
                Self::ascii_preview_apply(AsciiEditTool::Tree, style, &mut preview, *start, cur);
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::Marquee { start } => {
                self.ascii.selection = Some((drag.id, *start, cur));
            }
            AsciiEditDragKind::MoveSelection {
                src_min,
                src_max,
                grab_offset,
            } => {
                let dst_x = cur.0 as isize - grab_offset.0;
                let dst_y = cur.1 as isize - grab_offset.1;
                let mut preview = baseline.clone();
                let (new_min, new_max) =
                    preview.move_region_from(&baseline, *src_min, *src_max, dst_x, dst_y);
                self.ascii.selection = Some((drag.id, new_min, new_max));
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
        }
        self.drag = Some(Drag::AsciiEdit(drag));
    }

    pub(super) fn finish_ascii_edit_drag(&mut self, _drag: AsciiEditDrag) {
        if self.session.active_modal() == Some(ModalKind::PayloadEdit) {
            let _ = self.session.modal_confirm();
        }
    }

    pub(super) fn handle_ascii_edit_key(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.context().mode() != EditorMode::EditAscii
            || self.inline_edit.target.is_some()
        {
            return false;
        }
        let mods = ev.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        let key = ev.keystroke.key.as_str();
        if matches!(key, "escape" | "tab")
            || (ctrl && matches!(key, "z" | "y" | "s" | "o" | "n" | "w" | "q"))
        {
            return false;
        }
        let Some(id) = self.active_ascii_id() else {
            return false;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            return false;
        };
        let w = ascii.grid_width;
        let h = ascii.grid_height;
        if w == 0 || h == 0 {
            return false;
        }

        if ctrl {
            match key {
                "a" => {
                    self.ascii.selection = Some((id, (0, 0), (w - 1, h - 1)));
                    cx.notify();
                    return true;
                }
                "c" => {
                    let text = if let Some((sid, a, b)) = self.ascii.selection
                        && sid == id
                    {
                        ascii.copy_region(a, b)
                    } else {
                        ascii.copy_text_raw()
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.show_toast(SnackbarKind::Info, "Copied ASCII region", cx);
                    return true;
                }
                "x" => {
                    if let Some((sid, a, b)) = self.ascii.selection
                        && sid == id
                    {
                        let text = ascii.copy_region(a, b);
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        if ascii.clear_region(a, b) {
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: false,
                            });
                        }
                        self.show_toast(SnackbarKind::Info, "Cut ASCII region", cx);
                        cx.notify();
                        return true;
                    }
                    return false;
                }
                "v" => {
                    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                        return true;
                    };
                    let (px0, py0) = if self.ascii.tool == AsciiEditTool::Text {
                        self.ascii
                            .text_cursor
                            .and_then(|(cid, col, row, _)| (cid == id).then_some((col, row)))
                            .unwrap_or((0, 0))
                    } else if let Some((sid, a, b)) = self.ascii.selection
                        && sid == id
                    {
                        (a.0.min(b.0), a.1.min(b.1))
                    } else {
                        (0, 0)
                    };
                    if ascii.paste_text(px0, py0, &text) {
                        let _ = self.session.exec(SetAsciiArtboard {
                            id,
                            ascii,
                            coalesce: false,
                        });
                        cx.notify();
                    }
                    return true;
                }
                _ => return false,
            }
        }

        if self.ascii.tool == AsciiEditTool::Text
            && let Some((cid, mut col, mut row, mut anchor_col)) = self.ascii.text_cursor
            && cid == id
        {
            col = col.min(w - 1);
            row = row.min(h - 1);
            anchor_col = anchor_col.min(w - 1);
            match key {
                "left" => {
                    col = col.saturating_sub(1);
                    anchor_col = col;
                }
                "right" => {
                    col = (col + 1).min(w - 1);
                    anchor_col = col;
                }
                "up" => {
                    row = row.saturating_sub(1);
                }
                "down" => {
                    row = (row + 1).min(h - 1);
                }
                "home" => {
                    col = 0;
                    anchor_col = 0;
                }
                "end" => {
                    col = w - 1;
                }
                "enter" | "return" => {
                    col = anchor_col;
                    row = (row + 1).min(h - 1);
                }
                "backspace" => {
                    if col > 0 {
                        col -= 1;
                    } else if row > 0 {
                        row -= 1;
                        col = w - 1;
                    }
                    if ascii.set_char(col, row, ' ') {
                        let _ = self.session.exec(SetAsciiArtboard {
                            id,
                            ascii,
                            coalesce: true,
                        });
                    }
                }
                "delete" => {
                    if ascii.set_char(col, row, ' ') {
                        let _ = self.session.exec(SetAsciiArtboard {
                            id,
                            ascii,
                            coalesce: true,
                        });
                    }
                }
                _ if !mods.alt => {
                    let ch = ev
                        .keystroke
                        .key_char
                        .as_deref()
                        .and_then(|s| s.chars().next())
                        .or_else(|| (key == "space").then_some(' '));
                    if let Some(ch) = ch
                        && !ch.is_control()
                    {
                        if ascii.set_char(col, row, ch) {
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: true,
                            });
                        }
                        if col + 1 < w {
                            col += 1;
                        } else if row + 1 < h {
                            col = anchor_col;
                            row += 1;
                        }
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
            self.ascii.text_cursor = Some((id, col, row, anchor_col));
            cx.notify();
            return true;
        }

        if matches!(key, "delete" | "backspace")
            && let Some((sid, a, b)) = self.ascii.selection
            && sid == id
        {
            if ascii.clear_region(a, b) {
                let _ = self.session.exec(SetAsciiArtboard {
                    id,
                    ascii,
                    coalesce: false,
                });
                cx.notify();
            }
            return true;
        }

        false
    }

    pub(super) fn ascii_char_picker_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.ascii.char_picker_open || self.session.context().mode() != EditorMode::EditAscii {
            return None;
        }
        let id = self.active_ascii_id()?;
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return None;
        };
        const CATEGORIES: &[(&str, &[char])] = &[
            (
                "Box Drawing Light",
                &[
                    '─', '│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼', '╌', '╎', '╭', '╮', '╰',
                    '╯',
                ],
            ),
            (
                "Box Drawing Heavy",
                &['━', '┃', '┏', '┓', '┗', '┛', '┣', '┫', '┳', '┻', '╋'],
            ),
            (
                "Box Drawing Double",
                &['═', '║', '╔', '╗', '╚', '╝', '╠', '╣', '╦', '╩', '╬'],
            ),
            (
                "Blocks & Shades",
                &['█', '▓', '▒', '░', '▀', '▄', '▌', '▐', '■', '□', '▪', '▫'],
            ),
            (
                "Arrows & Triangles",
                &[
                    '←', '→', '↑', '↓', '↔', '↕', '↖', '↗', '↘', '↙', '▲', '▼', '◀', '▶', '△', '▽',
                    '◁', '▷',
                ],
            ),
            (
                "Geometric & Symbols",
                &[
                    '●', '○', '◉', '◎', '◆', '◇', '★', '☆', '✓', '✔', '✕', '✖', '•', '·', '※', '±',
                    '×', '÷', '∞',
                ],
            ),
            (
                "Basic ASCII",
                &[
                    '+', '-', '|', '/', '\\', '*', '#', '@', '=', '~', '^', '_', '.', ':', ';',
                    '!', '?',
                ],
            ),
        ];

        let view = cx.entity();
        let active_char = ascii.primary_char;
        let geometry = self.ascii.char_picker_geometry.unwrap_or_else(|| {
            ModalGeometry::centered(
                viewport,
                size(px(372.0), px(420.0)),
                size(px(300.0), px(260.0)),
            )
        });

        let mut sections = Frame::medium()
            .transparent()
            .theme(theme.clone())
            .density(density);

        for (cat_idx, (label, chars)) in CATEGORIES.iter().enumerate() {
            let mut grid = div()
                .flex()
                .flex_wrap()
                .gap(px(theme.frame.gap(FrameTier::Small)));
            for (char_idx, &ch) in chars.iter().enumerate() {
                let selected = ch == active_char;
                let btn = Button::new(ch.to_string())
                    .id(SharedString::from(format!(
                        "ascii-char-{cat_idx}-{char_idx}"
                    )))
                    .small()
                    .ghost()
                    .selected(selected)
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_ascii(cx, |board| board.set_primary_char(ch));
                                if matches!(
                                    this.ascii.tool,
                                    AsciiEditTool::Eraser
                                        | AsciiEditTool::Pan
                                        | AsciiEditTool::Eyedropper
                                ) {
                                    this.ascii.tool = AsciiEditTool::Pen;
                                }
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);
                grid = grid.child(div().font_family(MONO_FONT_FAMILY).child(btn));
            }
            let row = Frame::small()
                .surface(SurfaceKind::Panel)
                .theme(theme.clone())
                .density(density)
                .child(grid);
            sections = sections.child(
                Column::new()
                    .fill()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        UiText::new(*label)
                            .xs()
                            .muted()
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(row),
            );
        }

        let scroll_body = div()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(
                div()
                    .id("ascii-char-picker-scroll")
                    .w_full()
                    .max_h(px(340.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.ascii.char_picker_scroll)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(sections),
            )
            .child(
                gpui_duckx::ScrollEdgeFade::vertical(&self.ascii.char_picker_scroll)
                    .surface(gpui_duckx::SurfaceKind::Modal)
                    .theme(theme.clone())
                    .density(density),
            );

        Some(
            Modal::new("Character Picker")
                .id("ascii-char-picker")
                .icon("keyboard")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.char_picker_geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.char_picker_open = false;
                            cx.notify();
                        });
                    }
                })
                .child(scroll_body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }
}
