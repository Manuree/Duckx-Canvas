//! Inline TextSession editing, text/code/markdown splices & formatting, document & Copy Files card clicks/scrolls.

use std::sync::Arc;

use super::*;

pub(super) struct InlineEditSpec {
    pub(super) id: ObjectId,
    pub(super) target: EditTarget,
    pub(super) content: String,
    pub(super) select_all: bool,
    pub(super) single_line: bool,
    pub(super) tab_inserts_spaces: bool,
    pub(super) cancel_reverts: bool,
}

impl Editor {
    pub(super) fn drop_text_edit(&mut self) {
        self.inline_edit.subscription = None;
        self.inline_edit.session = None;
        self.inline_edit.target = None;
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.styles.presets_open = false;
        self.styles.preset_context_menu = None;
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.session.set_mode(EditorMode::Object);
        self.session.break_text_burst();
    }

    pub(crate) fn finish_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.target.is_none() && self.inline_edit.session.is_none() {
            return;
        }
        if let Some(target) = self.inline_edit.target
            && let Some(draft) = self
                .inline_edit
                .session
                .as_ref()
                .map(|session| session.read(cx).content().to_string())
        {
            match target {
                EditTarget::CodeFilename(id) => {
                    if let Some(Payload::CodeBlock(mut code)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = code.filename.to_string();
                        code.set_filename(&draft);
                        if code.filename.as_ref() != previous {
                            let _ = self.session.exec(SetCodeBlock {
                                id,
                                code_block: code,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::MarkdownFilename(id) => {
                    if let Some(Payload::Markdown(mut md)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = md.filename.to_string();
                        md.set_filename(&draft, id.index() as usize + 1);
                        if md.filename.as_ref() != previous {
                            let _ = self.session.exec(SetMarkdown {
                                id,
                                markdown: md,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::TodoTitle(id) => {
                    if let Some(Payload::TodoList(mut todo)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = todo.title.to_string();
                        todo.set_title(&draft);
                        if todo.title.as_ref() != previous {
                            let _ = self.session.exec(SetTodoList {
                                id,
                                todo_list: todo,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::ColorPaletteTitle(id) => {
                    if let Some(Payload::ColorPalette(mut pal)) =
                        self.session.document().object_payload(id)
                        && pal.set_title(draft.as_str())
                    {
                        let _ = self.session.exec(SetColorPalette {
                            id,
                            palette: pal,
                            coalesce: false,
                        });
                    }
                }
                EditTarget::ColorPaletteSwatchName(id, swatch_id) => {
                    if let Some(Payload::ColorPalette(mut pal)) =
                        self.session.document().object_payload(id)
                        && pal.update_swatch(swatch_id, Some(Arc::from(draft.as_str())), None)
                    {
                        let _ = self.session.exec(SetColorPalette {
                            id,
                            palette: pal,
                            coalesce: false,
                        });
                    }
                }
                EditTarget::TodoTaskLabel(id, task_id) => {
                    if let Some(Payload::TodoList(mut todo)) =
                        self.session.document().object_payload(id)
                        && let Some(previous) = todo.task(task_id).map(|t| t.label.to_string())
                        && previous != draft
                    {
                        todo.set_task_label(task_id, &draft);
                        let _ = self.session.exec(SetTodoList {
                            id,
                            todo_list: todo,
                            coalesce: false,
                        });
                    }
                }
                EditTarget::ScheduledTasksTitle(id) => {
                    if let Some(Payload::ScheduledTasks(mut grid)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = grid.title.to_string();
                        grid.set_title(&draft);
                        if grid.title.as_ref() != previous {
                            let _ = self.session.exec(SetScheduledTasks {
                                id,
                                scheduled_tasks: grid,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::ScheduledTaskName(id, task_id) => {
                    if let Some(Payload::ScheduledTasks(mut grid)) =
                        self.session.document().object_payload(id)
                        && let Some(previous) = grid.task(task_id).map(|t| t.name.to_string())
                        && previous != draft
                    {
                        grid.set_task_name(task_id, &draft);
                        let _ = self.session.exec(SetScheduledTasks {
                            id,
                            scheduled_tasks: grid,
                            coalesce: false,
                        });
                    }
                }
                EditTarget::ScheduledBarName(id, task_id, bar_id) => {
                    if let Some(Payload::ScheduledTasks(mut grid)) =
                        self.session.document().object_payload(id)
                        && let Some(previous) =
                            grid.bar(task_id, bar_id).map(|b| b.name.to_string())
                        && previous != draft
                    {
                        grid.set_bar_name(task_id, bar_id, &draft);
                        let _ = self.session.exec(SetScheduledTasks {
                            id,
                            scheduled_tasks: grid,
                            coalesce: false,
                        });
                    }
                }
                EditTarget::AsciiTitle(id) => {
                    if let Some(Payload::AsciiArtboard(mut ascii)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = ascii.title.to_string();
                        ascii.set_title(&draft);
                        if ascii.title.as_ref() != previous {
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::CopyFilesLabel(id) => {
                    if let Some(Payload::CopyFiles(mut cf)) =
                        self.session.document().object_payload(id)
                    {
                        let previous = cf.label.to_string();
                        let trimmed = draft.trim();
                        let next_label = if trimmed.is_empty() {
                            CopyFiles::DEFAULT_LABEL
                        } else {
                            trimmed
                        };
                        cf.set_label(next_label);
                        if cf.label.as_ref() != previous {
                            let _ = self.session.exec(SetCopyFiles {
                                id,
                                copy_files: cf,
                                coalesce: false,
                            });
                        }
                    }
                }
                EditTarget::FrameName(id) => {
                    let trimmed = draft.trim();
                    if !trimmed.is_empty() {
                        let _ = self.session.exec(RenameObject {
                            id,
                            name: trimmed.to_string(),
                        });
                    }
                }
                EditTarget::NodeName(id) => {
                    let trimmed = draft.trim();
                    if !trimmed.is_empty() {
                        let _ = self.session.exec(RenameObject {
                            id,
                            name: trimmed.to_string(),
                        });
                    } else if self.session.document().is_reroute(id) {
                        let had_custom_name = self
                            .session
                            .document()
                            .object(id)
                            .map(|obj| {
                                let cur = obj.name().trim();
                                !cur.is_empty() && !cur.eq_ignore_ascii_case("Reroute")
                            })
                            .unwrap_or(false);
                        if had_custom_name {
                            let _ = self.session.exec(RenameObject {
                                id,
                                name: String::new(),
                            });
                        }
                    }
                }
                EditTarget::Text(_)
                | EditTarget::CodeBody(_)
                | EditTarget::MarkdownBody(_)
                | EditTarget::Bookmark(_)
                | EditTarget::TodoTaskDetail(_, _) => {}
            }
        }
        self.drop_text_edit();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.target.is_none() && self.inline_edit.session.is_none() {
            return;
        }
        self.drop_text_edit();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn start_inline_session(
        &mut self,
        spec: InlineEditSpec,
        on_change: impl Fn(
            &mut Editor,
            std::ops::Range<usize>,
            String,
            &mut Window,
            &mut Context<Editor>,
        ) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InlineEditSpec {
            id,
            target,
            content,
            select_all,
            single_line,
            tab_inserts_spaces,
            cancel_reverts,
        } = spec;
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditText);
        self.session.set_tool(ToolKind::Select);
        self.drag = None;
        self.session.break_text_burst();
        self.inline_edit.target = Some(target);
        let view = cx.entity().downgrade();
        let session = cx.new(|cx| {
            let mut ts = TextSession::new(
                cx,
                content,
                select_all,
                {
                    let view = view.clone();
                    move |range, replacement, window, app| {
                        let replacement = replacement.to_string();
                        let _ = view.update(app, |editor, cx| {
                            on_change(editor, range, replacement, window, cx);
                        });
                    }
                },
                {
                    let view = view.clone();
                    move |window, app| {
                        let _ = view.update(app, |editor, cx| editor.finish_text_edit(window, cx));
                    }
                },
            );
            ts.single_line = single_line;
            ts.tab_inserts_spaces = tab_inserts_spaces;
            if cancel_reverts {
                let view = view.clone();
                ts.set_on_cancel(move |window, app| {
                    let _ = view.update(app, |editor, cx| editor.cancel_text_edit(window, cx));
                });
            }
            ts
        });
        self.inline_edit.subscription = Some(cx.observe(&session, |_, _, cx| cx.notify()));
        self.inline_edit.session = Some(session.clone());
        window.defer(cx, move |window, cx| {
            session.update(cx, |session, cx| {
                session.focus_handle.focus(window, cx);
            });
        });
        cx.notify();
    }

    pub(crate) fn begin_text_edit(
        &mut self,
        id: ObjectId,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::Text(text)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = text.content.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::Text(id),
                content,
                select_all,
                single_line: false,
                tab_inserts_spaces: false,
                cancel_reverts: false,
            },
            |editor, range, replacement, _, cx| editor.apply_text_splice(range, &replacement, cx),
            window,
            cx,
        );
    }

    pub(super) fn begin_bookmark_edit(
        &mut self,
        id: ObjectId,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::Bookmark(bm)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = bm.label.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::Bookmark(id),
                content,
                select_all,
                single_line: false,
                tab_inserts_spaces: false,
                cancel_reverts: false,
            },
            |editor, range, replacement, window, cx| {
                editor.apply_bookmark_splice(range, &replacement, window, cx)
            },
            window,
            cx,
        );
    }

    pub(super) fn begin_code_body_edit(
        &mut self,
        id: ObjectId,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::CodeBlock(code)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = code.code.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::CodeBody(id),
                content,
                select_all,
                single_line: false,
                tab_inserts_spaces: true,
                cancel_reverts: false,
            },
            |editor, range, replacement, _, cx| editor.apply_code_splice(range, &replacement, cx),
            window,
            cx,
        );
    }

    pub(super) fn begin_code_filename_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::CodeBlock(code)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = code.filename.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::CodeFilename(id),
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

    pub(super) fn begin_markdown_body_edit(
        &mut self,
        id: ObjectId,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::Markdown(md)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = md.markdown.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::MarkdownBody(id),
                content,
                select_all,
                single_line: false,
                tab_inserts_spaces: false,
                cancel_reverts: false,
            },
            |editor, range, replacement, _, cx| {
                editor.apply_markdown_splice(range, &replacement, cx)
            },
            window,
            cx,
        );
    }

    pub(super) fn begin_markdown_filename_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::Markdown(md)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = md.filename.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::MarkdownFilename(id),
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

    pub(crate) fn begin_frame_name_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::Frame(_))
        ) {
            return;
        }
        let Some(content) = self
            .session
            .document()
            .object(id)
            .map(|object| object.name().to_string())
        else {
            return;
        };
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::FrameName(id),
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

    pub(crate) fn begin_node_name_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        let Some(duckx_core::Payload::Node(node)) = self.session.document().object_payload(id)
        else {
            return;
        };
        if matches!(
            node.params,
            duckx_core::NodeParams::GroupInput | duckx_core::NodeParams::GroupOutput
        ) {
            return;
        }
        let Some(object) = self.session.document().object(id) else {
            return;
        };
        let content = if node.kind() == duckx_core::NodeKind::Reroute {
            let cur = object.name().trim();
            if cur.is_empty() || cur.eq_ignore_ascii_case("Reroute") {
                String::new()
            } else {
                object.name().to_string()
            }
        } else if object.name().trim().is_empty() {
            match &node.params {
                duckx_core::NodeParams::Custom(custom) if !custom.title.trim().is_empty() => {
                    custom.title.clone()
                }
                duckx_core::NodeParams::Custom(custom) if !custom.type_id.trim().is_empty() => {
                    custom.type_id.clone()
                }
                _ => node.kind().default_title().to_string(),
            }
        } else {
            object.name().to_string()
        };
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::NodeName(id),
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

    pub(super) fn begin_todo_title_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::TodoList(todo)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = todo.title.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::TodoTitle(id),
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

    pub(super) fn begin_color_palette_title_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::ColorPalette(pal)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = pal.title.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::ColorPaletteTitle(id),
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

    pub(super) fn begin_color_palette_swatch_name_edit(
        &mut self,
        id: ObjectId,
        swatch_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::ColorPalette(pal)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(swatch) = pal.swatches.iter().find(|s| s.id == swatch_id) else {
            return;
        };
        let content = swatch.name.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::ColorPaletteSwatchName(id, swatch_id),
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

    pub(super) fn begin_todo_task_label_edit(
        &mut self,
        id: ObjectId,
        task_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::TodoList(todo)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(task) = todo.task(task_id) else {
            return;
        };
        let content = task.label.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::TodoTaskLabel(id, task_id),
                content,
                select_all: false,
                single_line: true,
                tab_inserts_spaces: false,
                cancel_reverts: true,
            },
            |_, _, _, _, cx| cx.notify(),
            window,
            cx,
        );
    }

    pub(super) fn begin_todo_task_detail_edit(
        &mut self,
        id: ObjectId,
        task_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::TodoList(todo)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(task) = todo.task(task_id) else {
            return;
        };
        let content = TodoList::detail_for_edit(&task.detail).to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::TodoTaskDetail(id, task_id),
                content,
                select_all: false,
                single_line: false,
                tab_inserts_spaces: false,
                cancel_reverts: false,
            },
            |editor, range, replacement, _, cx| {
                editor.apply_todo_detail_splice(range, &replacement, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn apply_todo_detail_splice(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(EditTarget::TodoTaskDetail(id, task_id)) = self.inline_edit.target else {
            return;
        };
        let Some(Payload::TodoList(mut todo)) = self.session.document().object_payload(id) else {
            return;
        };
        if todo.splice_task_detail(task_id, range, replacement) {
            let _ = self.session.exec(SetTodoList {
                id,
                todo_list: todo,
                coalesce: true,
            });
            cx.notify();
        }
    }

    pub(super) fn try_document_header_button_click(
        &mut self,
        id: ObjectId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(payload) = self.session.document().object_payload(id) else {
            return false;
        };
        if !matches!(payload, Payload::CodeBlock(_) | Payload::Markdown(_)) {
            return false;
        }
        let Some(bounds) = project_bounds(&self.session, id) else {
            return false;
        };
        let zoom = self.session.context().viewport().zoom();
        let layout =
            DocumentHeaderLayout::compute(bounds, zoom, matches!(payload, Payload::Markdown(_)));
        let Some(action) = layout
            .buttons
            .iter()
            .find(|(_, rect)| rect.contains(&at))
            .map(|(action, _)| *action)
        else {
            return false;
        };
        self.session.select_only(id);
        match (action, payload) {
            (DocumentHeaderAction::TogglePreview, Payload::Markdown(mut md)) => {
                md.toggle_preview();
                let _ = self.session.exec(SetMarkdown {
                    id,
                    markdown: md,
                    coalesce: false,
                });
            }
            (DocumentHeaderAction::ToggleTheme, Payload::CodeBlock(mut code)) => {
                code.toggle_theme();
                let _ = self.session.exec(SetCodeBlock {
                    id,
                    code_block: code,
                    coalesce: false,
                });
            }
            (DocumentHeaderAction::ToggleTheme, Payload::Markdown(mut md)) => {
                md.toggle_theme();
                let _ = self.session.exec(SetMarkdown {
                    id,
                    markdown: md,
                    coalesce: false,
                });
            }
            (DocumentHeaderAction::Copy, Payload::CodeBlock(code)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(code.code.to_string()));
                self.show_toast(SnackbarKind::Info, "Code copied to clipboard", cx);
            }
            (DocumentHeaderAction::Copy, Payload::Markdown(md)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(md.markdown.to_string()));
                self.show_toast(SnackbarKind::Info, "Markdown copied to clipboard", cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn try_begin_document_edit(
        &mut self,
        id: ObjectId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(payload) = self.session.document().object_payload(id) else {
            return false;
        };
        match payload {
            Payload::Text(_) => {
                self.begin_text_edit(id, false, window, cx);
                true
            }
            Payload::Bookmark(_) => {
                self.begin_bookmark_edit(id, false, window, cx);
                true
            }
            Payload::CodeBlock(_) => {
                let Some(bounds) = project_bounds(&self.session, id) else {
                    return false;
                };
                let zoom = self.session.context().viewport().zoom();
                let layout = DocumentHeaderLayout::compute(bounds, zoom, false);
                if layout.header_bounds.contains(&at) {
                    if layout.buttons.iter().any(|(_, rect)| rect.contains(&at)) {
                        return false;
                    }
                    self.begin_code_filename_edit(id, window, cx);
                    true
                } else if layout.body_bounds.contains(&at) {
                    self.begin_code_body_edit(id, false, window, cx);
                    true
                } else {
                    false
                }
            }
            Payload::Markdown(mut md) => {
                let Some(bounds) = project_bounds(&self.session, id) else {
                    return false;
                };
                let zoom = self.session.context().viewport().zoom();
                let layout = DocumentHeaderLayout::compute(bounds, zoom, true);
                if layout.header_bounds.contains(&at) {
                    if layout.buttons.iter().any(|(_, rect)| rect.contains(&at)) {
                        return false;
                    }
                    self.begin_markdown_filename_edit(id, window, cx);
                    true
                } else if layout.body_bounds.contains(&at) {
                    if md.preview {
                        md.preview = false;
                        let _ = self.session.exec(SetMarkdown {
                            id,
                            markdown: md,
                            coalesce: false,
                        });
                    }
                    self.begin_markdown_body_edit(id, false, window, cx);
                    true
                } else {
                    false
                }
            }
            Payload::AsciiArtboard(ascii) => {
                let Some(layout) = ascii_artboard_layout_for(&self.session, id, &ascii) else {
                    return false;
                };
                match layout.hit_test(at) {
                    Some(AsciiHitZone::Header) => {
                        self.begin_ascii_title_edit(id, window, cx);
                        true
                    }
                    Some(AsciiHitZone::GridCell(_, _)) => {
                        self.enter_ascii_edit_mode(id);
                        self.focus.focus(window, cx);
                        cx.notify();
                        true
                    }
                    None => false,
                }
            }
            Payload::ComicGrid(grid) => {
                let hit_leaf = self.session.document().object(id).and_then(|object| {
                    let local = crate::project::screen_to_comic_local(
                        &grid,
                        object.transform(),
                        self.session.context().viewport(),
                        at,
                    );
                    grid.hit_leaf_id(local)
                });
                self.enter_comic_edit_mode(id);
                self.comic.selected_leaf = hit_leaf;
                self.focus.focus(window, cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn active_text_selection(
        &self,
        id: ObjectId,
        cx: &gpui::App,
    ) -> Option<std::ops::Range<usize>> {
        if self.inline_edit.target != Some(EditTarget::Text(id)) {
            return None;
        }
        let range = self.inline_edit.session.as_ref()?.read(cx).selected_range();
        (!range.is_empty()).then_some(range)
    }

    pub(crate) fn active_markdown_selection(
        &self,
        id: ObjectId,
        cx: &gpui::App,
    ) -> Option<std::ops::Range<usize>> {
        if self.inline_edit.target != Some(EditTarget::MarkdownBody(id)) {
            return None;
        }
        let range = self.inline_edit.session.as_ref()?.read(cx).selected_range();
        (!range.is_empty()).then_some(range)
    }

    pub(super) fn apply_text_splice(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(EditTarget::Text(id)) = self.inline_edit.target else {
            return;
        };
        let Some(Payload::Text(mut text)) = self.session.document().object_payload(id) else {
            return;
        };
        text.splice_content(range, replacement);
        let _ = self.session.exec(SetText {
            id,
            text,
            coalesce: true,
        });
        cx.notify();
    }

    pub(super) fn apply_code_splice(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(EditTarget::CodeBody(id)) = self.inline_edit.target else {
            return;
        };
        let Some(Payload::CodeBlock(mut code)) = self.session.document().object_payload(id) else {
            return;
        };
        code.splice_code(range, replacement);
        let _ = self.session.exec(SetCodeBlock {
            id,
            code_block: code,
            coalesce: true,
        });
        cx.notify();
    }

    pub(super) fn apply_markdown_splice(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(EditTarget::MarkdownBody(id)) = self.inline_edit.target else {
            return;
        };
        let Some(Payload::Markdown(mut md)) = self.session.document().object_payload(id) else {
            return;
        };
        md.splice_markdown(range, replacement);
        let _ = self.session.exec(SetMarkdown {
            id,
            markdown: md,
            coalesce: true,
        });
        cx.notify();
    }

    pub(super) fn apply_bookmark_splice(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(EditTarget::Bookmark(id)) = self.inline_edit.target else {
            return;
        };
        let Some(Payload::Bookmark(mut bm)) = self.session.document().object_payload(id) else {
            return;
        };
        bm.splice_label(range, replacement);
        bm.measure_and_apply_width(&mut GpuiTextMeasurer(window));
        let _ = self.session.exec(SetBookmark {
            id,
            bookmark: bm,
            coalesce: true,
        });
        cx.notify();
    }

    pub(crate) fn edit_active_text(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut Text),
    ) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let inline = self.inline_edit.target == Some(EditTarget::Text(id));
        let ranged = self.active_text_selection(id, cx).is_some();
        if !inline
            && !ranged
            && let Some(ids) =
                self.uniform_selected_ids(|payload| matches!(payload, Payload::Text(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::Text(mut text)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = text.clone();
                mutate(&mut text);
                if text != before {
                    updates.push((id, Payload::Text(text)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some(Payload::Text(mut text)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut text);
        let _ = self.session.exec(SetText {
            id,
            text,
            coalesce: inline,
        });
        self.checkpoint_recent_style(id);
        cx.notify();
    }

    pub(crate) fn edit_active_bookmark(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut Bookmark),
    ) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let inline = self.inline_edit.target == Some(EditTarget::Bookmark(id));
        if !inline
            && let Some(ids) =
                self.uniform_selected_ids(|payload| matches!(payload, Payload::Bookmark(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::Bookmark(mut bookmark)) =
                    self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = bookmark.clone();
                mutate(&mut bookmark);
                if bookmark != before {
                    updates.push((id, Payload::Bookmark(bookmark)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some(Payload::Bookmark(mut bookmark)) = self.session.document().object_payload(id)
        else {
            return;
        };
        mutate(&mut bookmark);
        let _ = self.session.exec(SetBookmark {
            id,
            bookmark,
            coalesce: inline,
        });
        cx.notify();
    }

    pub(crate) fn edit_active_code_block(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut CodeBlock),
    ) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let inline = self.inline_edit.target == Some(EditTarget::CodeBody(id));
        if !inline
            && let Some(ids) =
                self.uniform_selected_ids(|payload| matches!(payload, Payload::CodeBlock(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::CodeBlock(mut code)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = code.clone();
                mutate(&mut code);
                if code != before {
                    updates.push((id, Payload::CodeBlock(code)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some(Payload::CodeBlock(mut code)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut code);
        let _ = self.session.exec(SetCodeBlock {
            id,
            code_block: code,
            coalesce: inline,
        });
        cx.notify();
    }

    pub(crate) fn edit_active_markdown(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut Markdown),
    ) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let inline = self.inline_edit.target == Some(EditTarget::MarkdownBody(id));
        if !inline
            && let Some(ids) =
                self.uniform_selected_ids(|payload| matches!(payload, Payload::Markdown(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::Markdown(mut md)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = md.clone();
                mutate(&mut md);
                if md != before {
                    updates.push((id, Payload::Markdown(md)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some(Payload::Markdown(mut md)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut md);
        let _ = self.session.exec(SetMarkdown {
            id,
            markdown: md,
            coalesce: inline,
        });
        cx.notify();
    }

    pub(crate) fn copy_active_document(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        match self.session.document().object_payload(id) {
            Some(Payload::CodeBlock(code)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(code.code.to_string()));
                self.show_toast(SnackbarKind::Info, "Code copied to clipboard", cx);
            }
            Some(Payload::Markdown(md)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(md.markdown.to_string()));
                self.show_toast(SnackbarKind::Info, "Markdown copied to clipboard", cx);
            }
            _ => {}
        }
    }

    pub(crate) fn apply_markdown_format(&mut self, format: MarkdownFormat, cx: &mut Context<Self>) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let Some(Payload::Markdown(mut md)) = self.session.document().object_payload(id) else {
            return;
        };
        let editing_body = self.inline_edit.target == Some(EditTarget::MarkdownBody(id));
        let selection = if editing_body {
            self.inline_edit
                .session
                .as_ref()
                .map(|session| session.read(cx).selected_range())
        } else {
            None
        };
        let next_selection = md.apply_format(format, selection);
        if editing_body {
            md.preview = false;
        }
        let updated_text = md.markdown.to_string();
        let _ = self.session.exec(SetMarkdown {
            id,
            markdown: md,
            coalesce: editing_body,
        });
        if editing_body && let Some(session) = self.inline_edit.session.clone() {
            let end = updated_text.len();
            let range = next_selection.unwrap_or(end..end);
            session.update(cx, |session, cx| {
                session.set_content(updated_text, range, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn try_scroll_selected_document(
        &mut self,
        at: Point<Pixels>,
        delta: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        if delta.abs() <= f32::EPSILON {
            return false;
        }
        let zoom = self.session.context().viewport().zoom();
        let selected: Vec<ObjectId> = self.session.selection().iter().collect();
        for id in selected.into_iter().rev() {
            let Some(payload) = self.session.document().object_payload(id) else {
                continue;
            };
            let Some(bounds) = project_bounds(&self.session, id) else {
                continue;
            };
            if !bounds.contains(&at) {
                continue;
            }
            match payload {
                Payload::CodeBlock(code) => {
                    let layout = DocumentHeaderLayout::compute(bounds, zoom, false);
                    if !layout.body_bounds.contains(&at) {
                        continue;
                    }
                    let max_line = code.max_scroll_line();
                    if max_line == 0 {
                        return false;
                    }
                    let cur = self.inline_edit.code_scroll.get(&id).copied().unwrap_or(0);
                    let next = if delta > 0.0 {
                        cur.saturating_sub(3)
                    } else {
                        (cur + 3).min(max_line)
                    };
                    self.inline_edit.code_scroll.insert(id, next);
                    cx.notify();
                    return true;
                }
                Payload::Markdown(md) => {
                    let layout = DocumentHeaderLayout::compute(bounds, zoom, true);
                    if !layout.body_bounds.contains(&at) {
                        continue;
                    }
                    let editing_body =
                        self.inline_edit.target == Some(EditTarget::MarkdownBody(id));
                    if md.preview && !editing_body {
                        let max_off = md.max_preview_scroll_offset();
                        if max_off <= 0.0 {
                            return false;
                        }
                        let cur = self
                            .inline_edit
                            .markdown_scroll_offset
                            .get(&id)
                            .copied()
                            .unwrap_or(0.0);
                        let step = if delta > 0.0 { -36.0 } else { 36.0 };
                        let next = (cur + step).clamp(0.0, max_off);
                        self.inline_edit.markdown_scroll_offset.insert(id, next);
                        cx.notify();
                        return true;
                    } else {
                        let max_line = md.max_scroll_line();
                        if max_line == 0 {
                            return false;
                        }
                        let cur = self
                            .inline_edit
                            .markdown_scroll_line
                            .get(&id)
                            .copied()
                            .unwrap_or(0);
                        let next = if delta > 0.0 {
                            cur.saturating_sub(3)
                        } else {
                            (cur + 3).min(max_line)
                        };
                        self.inline_edit.markdown_scroll_line.insert(id, next);
                        cx.notify();
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn try_scroll_selected_copy_files(
        &mut self,
        at: Point<Pixels>,
        delta: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        if delta.abs() <= f32::EPSILON {
            return false;
        }
        let zoom = self.session.context().viewport().zoom();
        if CopyFiles::is_zoom_collapsed(zoom) {
            return false;
        }
        let selected: Vec<ObjectId> = self.session.selection().iter().collect();
        for id in selected.into_iter().rev() {
            let Some(Payload::CopyFiles(cf)) = self.session.document().object_payload(id) else {
                continue;
            };
            let status_filter = cf.status_filter;
            let _ = self.ensure_copy_files_widget_tree_cache(id, status_filter);
            let visible_count = self.copy_files_widget_visible_preview_count(id);
            let has_filter_row = self.copy_files_widget_has_preview_entries(id);
            let max_scroll = cf.max_scroll_y(visible_count, has_filter_row);
            if max_scroll <= 0.0 {
                continue;
            }
            let scan_state = self.copy_files.widget_scans.get(&id);
            let Some(layout) = copy_files_layout_for(&self.session, id, &cf, scan_state) else {
                continue;
            };
            if !layout.list_viewport_bounds.contains(&at) {
                continue;
            }
            let step = if delta > 0.0 { -28.0 } else { 28.0 };
            let next_scroll = (cf.scroll_y + step).clamp(0.0, max_scroll);
            if (next_scroll - cf.scroll_y).abs() <= f32::EPSILON {
                return true;
            }
            self.session
                .set_copy_files_scroll_y(id, next_scroll, visible_count, has_filter_row);
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn sync_copy_files_after_document_mutation(&mut self) {
        if let Some(widget_id) = self.copy_files.modal.as_ref().and_then(|m| m.widget_id)
            && !matches!(
                self.session.document().object_payload(widget_id),
                Some(Payload::CopyFiles(_))
            )
        {
            self.cancel_copy_files_modal_copy();
            self.copy_files.modal = None;
        }
        self.copy_files.widget_scans.retain(|id, _| {
            matches!(
                self.session.document().object_payload(*id),
                Some(Payload::CopyFiles(_))
            )
        });
        self.copy_files.background_scan.retain(|id, _| {
            matches!(
                self.session.document().object_payload(*id),
                Some(Payload::CopyFiles(_))
            )
        });
    }

    pub(super) fn begin_copy_files_label_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::CopyFiles(cf)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = cf.label.to_string();
        self.start_inline_session(
            InlineEditSpec {
                id,
                target: EditTarget::CopyFilesLabel(id),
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_copy_files_pointer_down(
        &mut self,
        id: ObjectId,
        at: Point<Pixels>,
        shift: bool,
        alt: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if alt || shift {
            return false;
        }
        if self.session.selection().len() > 1 && self.session.selection().contains(id) {
            return false;
        }
        let Some(Payload::CopyFiles(cf)) = self.session.document().object_payload(id) else {
            return false;
        };
        let status_filter = cf.status_filter;
        let _ = self.ensure_copy_files_widget_tree_cache(id, status_filter);
        let scan_state = self.copy_files.widget_scans.get(&id);
        let Some(layout) = copy_files_layout_for(&self.session, id, &cf, scan_state) else {
            return false;
        };
        let Some(zone) = layout.hit_test(at) else {
            return false;
        };
        match zone {
            CopyFilesHitZone::OpenModalButton => {
                self.session.select_only(id);
                self.menu = None;
                self.open_copy_files_modal(id, window, cx);
                true
            }
            CopyFilesHitZone::Header if click_count >= 2 => {
                self.begin_copy_files_label_edit(id, window, cx);
                true
            }
            CopyFilesHitZone::FilterChip(status) => {
                self.session.select_only(id);
                self.copy_files_widget_toggle_status_filter(id, canvas_status_to_core(status));
                cx.notify();
                true
            }
            CopyFilesHitZone::RowExpand(path) => {
                self.session.select_only(id);
                self.copy_files_widget_toggle_expand(id, path);
                cx.notify();
                true
            }
            CopyFilesHitZone::ScrollbarThumb => {
                self.session.select_only(id);
                self.drag = Some(Drag::CopyFilesScroll(CopyFilesScrollDrag {
                    widget_id: id,
                    initial_scroll_y: cf.scroll_y,
                    drag_start_y: at.y,
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            CopyFilesHitZone::ScrollbarTrack => {
                self.session.select_only(id);
                let visible_count = self.copy_files_widget_visible_preview_count(id);
                let has_filter_row = self.copy_files_widget_has_preview_entries(id);
                let max_scroll = cf.max_scroll_y(visible_count, has_filter_row);
                if max_scroll > 0.0
                    && let Some(track) = layout.scrollbar_track_bounds
                {
                    let rel = ((at.y - track.origin.y).as_f32()
                        / track.size.height.as_f32().max(1.0))
                    .clamp(0.0, 1.0);
                    let next_scroll = (rel * max_scroll).clamp(0.0, max_scroll);
                    self.session.set_copy_files_scroll_y(
                        id,
                        next_scroll,
                        visible_count,
                        has_filter_row,
                    );
                }
                cx.notify();
                true
            }
            CopyFilesHitZone::Header | CopyFilesHitZone::Body => false,
        }
    }
}
