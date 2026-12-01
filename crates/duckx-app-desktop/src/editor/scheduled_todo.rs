//! Todo List and Scheduled Tasks pointer interaction, timeline pan/scroll, and popovers.

use super::*;

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_todo_pointer_down(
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
        let Some(Payload::TodoList(mut todo)) = self.session.document().object_payload(id) else {
            return false;
        };
        let Some(layout) = todo_list_layout_for(&self.session, id, &todo) else {
            return false;
        };
        let Some(zone) = layout.hit_test(at) else {
            return false;
        };
        match zone {
            TodoHitZone::TaskCheckbox(task_id) => {
                self.session.select_only(id);
                if todo.toggle_task_completed(task_id) {
                    let _ = self.session.exec(SetTodoList {
                        id,
                        todo_list: todo,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            TodoHitZone::TaskExpand(task_id) => {
                self.session.select_only(id);
                if todo.toggle_task_expanded(task_id) {
                    let _ = self.session.exec(SetTodoList {
                        id,
                        todo_list: todo,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            TodoHitZone::TaskDelete(task_id) => {
                self.session.select_only(id);
                if todo.remove_task(task_id) {
                    let _ = self.session.exec(SetTodoList {
                        id,
                        todo_list: todo,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            TodoHitZone::FooterAdd => {
                self.session.select_only(id);
                todo.add_default_task();
                let _ = self.session.exec(SetTodoList {
                    id,
                    todo_list: todo,
                    coalesce: false,
                });
                cx.notify();
                true
            }
            TodoHitZone::Header if click_count >= 2 => {
                self.begin_todo_title_edit(id, window, cx);
                true
            }
            TodoHitZone::TaskLabel(task_id) if click_count >= 2 => {
                self.begin_todo_task_label_edit(id, task_id, window, cx);
                true
            }
            TodoHitZone::TaskDetail(task_id) if click_count >= 2 => {
                self.begin_todo_task_detail_edit(id, task_id, window, cx);
                true
            }
            TodoHitZone::TaskRow(task_id)
            | TodoHitZone::TaskLabel(task_id)
            | TodoHitZone::TaskDetail(task_id)
                if click_count < 2 && !layout.zoom_collapsed =>
            {
                self.session.select_only(id);
                self.drag = Some(Drag::TodoTaskReorder(TodoTaskReorderDrag {
                    list_id: id,
                    task_id,
                    origin_screen: Vec2::new(at.x.as_f32(), at.y.as_f32()),
                    active: false,
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(super) fn begin_scheduled_title_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::ScheduledTasks(grid)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = grid.title.to_string();
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.start_inline_session(
            super::inline_edit::InlineEditSpec {
                id,
                target: EditTarget::ScheduledTasksTitle(id),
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

    pub(super) fn begin_scheduled_task_name_edit(
        &mut self,
        id: ObjectId,
        task_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::ScheduledTasks(grid)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(task) = grid.task(task_id) else {
            return;
        };
        let content = task.name.to_string();
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.start_inline_session(
            super::inline_edit::InlineEditSpec {
                id,
                target: EditTarget::ScheduledTaskName(id, task_id),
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

    pub(super) fn begin_scheduled_bar_name_edit(
        &mut self,
        id: ObjectId,
        task_id: u64,
        bar_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::ScheduledTasks(grid)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bar) = grid.bar(task_id, bar_id) else {
            return;
        };
        let content = bar.name.to_string();
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.start_inline_session(
            super::inline_edit::InlineEditSpec {
                id,
                target: EditTarget::ScheduledBarName(id, task_id, bar_id),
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_scheduled_tasks_pointer_down(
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
        let Some(Payload::ScheduledTasks(mut grid)) = self.session.document().object_payload(id)
        else {
            return false;
        };
        let Some(layout) = scheduled_tasks_layout_for(&self.session, id, &grid) else {
            return false;
        };
        let Some(zone) = layout.hit_test(at) else {
            return false;
        };
        match zone {
            ScheduledTasksHitZone::GranularityButton => {
                self.session.select_only(id);
                self.scheduled.color_picker = None;
                if self.scheduled.view_menu == Some(id) {
                    self.scheduled.view_menu = None;
                } else {
                    self.scheduled.view_menu = Some(id);
                }
                cx.notify();
                true
            }
            ScheduledTasksHitZone::Header if click_count >= 2 => {
                self.begin_scheduled_title_edit(id, window, cx);
                true
            }
            ScheduledTasksHitZone::AddTaskButton => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                grid.add_default_task();
                let _ = self.session.exec(SetScheduledTasks {
                    id,
                    scheduled_tasks: grid,
                    coalesce: false,
                });
                cx.notify();
                true
            }
            ScheduledTasksHitZone::TaskColorChip(task_id) => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                if self.scheduled.color_picker == Some((id, task_id)) {
                    self.scheduled.color_picker = None;
                } else {
                    self.scheduled.color_picker = Some((id, task_id));
                }
                cx.notify();
                true
            }
            ScheduledTasksHitZone::TaskName(task_id) if click_count >= 2 => {
                self.begin_scheduled_task_name_edit(id, task_id, window, cx);
                true
            }
            ScheduledTasksHitZone::TaskDelete(task_id) => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                if grid.remove_task(task_id) {
                    let _ = self.session.exec(SetScheduledTasks {
                        id,
                        scheduled_tasks: grid,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            ScheduledTasksHitZone::BarDelete(task_id, bar_id) => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                if grid.remove_bar(task_id, bar_id) {
                    let _ = self.session.exec(SetScheduledTasks {
                        id,
                        scheduled_tasks: grid,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            ScheduledTasksHitZone::BarResizeStart(task_id, bar_id) => {
                let Some(bar) = grid.bar(task_id, bar_id).cloned() else {
                    return false;
                };
                if !self
                    .session
                    .invoke_payload_edit(id, CommittedEdit::ScheduledTasks)
                    .is_done()
                {
                    return false;
                }
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                self.drag = Some(Drag::ScheduledBar(ScheduledBarDrag {
                    grid_id: id,
                    task_id,
                    bar_id,
                    kind: ScheduledBarDragKind::ResizeStart,
                    initial_start: bar.start,
                    initial_end: bar.end,
                    drag_start_x: at.x.as_f32(),
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            ScheduledTasksHitZone::BarResizeEnd(task_id, bar_id) => {
                let Some(bar) = grid.bar(task_id, bar_id).cloned() else {
                    return false;
                };
                if !self
                    .session
                    .invoke_payload_edit(id, CommittedEdit::ScheduledTasks)
                    .is_done()
                {
                    return false;
                }
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                self.drag = Some(Drag::ScheduledBar(ScheduledBarDrag {
                    grid_id: id,
                    task_id,
                    bar_id,
                    kind: ScheduledBarDragKind::ResizeEnd,
                    initial_start: bar.start,
                    initial_end: bar.end,
                    drag_start_x: at.x.as_f32(),
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            ScheduledTasksHitZone::BarBody(task_id, bar_id) => {
                if click_count >= 2 {
                    self.begin_scheduled_bar_name_edit(id, task_id, bar_id, window, cx);
                    return true;
                }
                let Some(bar) = grid.bar(task_id, bar_id).cloned() else {
                    return false;
                };
                if !self
                    .session
                    .invoke_payload_edit(id, CommittedEdit::ScheduledTasks)
                    .is_done()
                {
                    return false;
                }
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                self.drag = Some(Drag::ScheduledBar(ScheduledBarDrag {
                    grid_id: id,
                    task_id,
                    bar_id,
                    kind: ScheduledBarDragKind::Move,
                    initial_start: bar.start,
                    initial_end: bar.end,
                    drag_start_x: at.x.as_f32(),
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            ScheduledTasksHitZone::EmptyTimelineCell { task_id, col_index } if click_count >= 2 => {
                let columns = grid.columns();
                let Some(column) = columns.get(col_index) else {
                    return false;
                };
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                if grid.add_bar(task_id, column.start, column.end).is_some() {
                    let _ = self.session.exec(SetScheduledTasks {
                        id,
                        scheduled_tasks: grid,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            ScheduledTasksHitZone::ScrollbarThumb => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                self.drag = Some(Drag::ScheduledScrollbar(ScheduledScrollbarDrag {
                    grid_id: id,
                    initial_scroll: grid.scroll_x,
                    drag_start_x: at.x.as_f32(),
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            ScheduledTasksHitZone::ScrollbarTrack => {
                self.session.select_only(id);
                self.scheduled.view_menu = None;
                self.scheduled.color_picker = None;
                let max_scroll = grid.max_scroll_x();
                let mut initial_scroll = grid.scroll_x;
                if max_scroll > 0.0
                    && let Some(thumb) = layout.scrollbar_thumb_bounds
                {
                    let track = layout.scrollbar_track_bounds;
                    let travel = (track.size.width - thumb.size.width).as_f32().max(0.0001);
                    let click_offset = (at.x - track.origin.x - thumb.size.width * 0.5).as_f32();
                    let next_scroll = (click_offset / travel * max_scroll).clamp(0.0, max_scroll);
                    if self.session.set_scheduled_tasks_scroll_x(id, next_scroll) {
                        initial_scroll = next_scroll;
                    }
                }
                self.drag = Some(Drag::ScheduledScrollbar(ScheduledScrollbarDrag {
                    grid_id: id,
                    initial_scroll,
                    drag_start_x: at.x.as_f32(),
                }));
                self.ensure_drag_poll(window, cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(super) fn try_scroll_selected_scheduled_tasks(
        &mut self,
        at: Point<Pixels>,
        delta: f32,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if delta.abs() <= f32::EPSILON {
            return false;
        }
        let zoom = self.session.context().viewport().zoom();
        if ScheduledTasks::is_zoom_collapsed(zoom) {
            return false;
        }
        let selected: Vec<ObjectId> = self.session.selection().iter().collect();
        for id in selected.into_iter().rev() {
            let Some(Payload::ScheduledTasks(grid)) = self.session.document().object_payload(id)
            else {
                continue;
            };
            let Some(bounds) = project_bounds(&self.session, id) else {
                continue;
            };
            if !bounds.contains(&at) {
                continue;
            }
            if shift {
                let delta_local = delta / zoom.max(0.05);
                self.session.scroll_scheduled_tasks_by(id, -delta_local);
                cx.notify();
                return true;
            }
            let local_x = (at.x - bounds.origin.x).as_f32() / zoom.max(0.05);
            let viewport_w = grid.timeline_viewport_width();
            let focus_x = if local_x >= grid.label_col_width {
                (local_x - grid.label_col_width).clamp(0.0, viewport_w)
            } else {
                viewport_w * 0.5
            };
            self.session
                .zoom_scheduled_tasks_at(id, focus_x, delta > 0.0);
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn begin_middle_timeline_pan(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.menu = None;
        let zoom = self.session.context().viewport().zoom();
        if ScheduledTasks::is_zoom_collapsed(zoom) {
            self.scheduled.middle_timeline_pan = None;
            return;
        }
        let viewport_bounds = self.session.context().viewport().world_bounds();
        let candidates = self.session.document().query_viewport(viewport_bounds);
        self.scheduled.middle_timeline_pan = candidates.into_iter().rev().find(|&id| {
            let Some(Payload::ScheduledTasks(grid)) = self.session.document().object_payload(id)
            else {
                return false;
            };
            scheduled_tasks_layout_for(&self.session, id, &grid)
                .is_some_and(|layout| layout.contains_timeline(at))
        });
        cx.notify();
    }

    pub(super) fn update_middle_timeline_pan(
        &mut self,
        delta: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.scheduled.middle_timeline_pan else {
            return false;
        };
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::ScheduledTasks(_))
        ) {
            self.scheduled.middle_timeline_pan = None;
            return false;
        }
        let zoom = self.session.context().viewport().zoom().max(0.05);
        let dx_local = delta.x.as_f32() / zoom;
        if self.session.scroll_scheduled_tasks_by(id, -dx_local) {
            cx.notify();
        }
        true
    }

    pub(super) fn scheduled_view_menu_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let grid_id = self.scheduled.view_menu?;
        let Payload::ScheduledTasks(grid) = self.session.document().object_payload(grid_id)? else {
            return None;
        };
        let layout = scheduled_tasks_layout_for(&self.session, grid_id, &grid)?;
        if layout.zoom_collapsed {
            return None;
        }
        let anchor = layout.granularity_button_bounds;
        let right = anchor.origin.x + anchor.size.width;
        let top = anchor.origin.y + anchor.size.height + px(4.0);
        let menu_w = px(124.0);
        let left = (right - menu_w).max(px(8.0));
        let current = grid.granularity;
        let view = cx.entity();

        let rows: Vec<AnyElement> = ALL_TIME_GRANULARITIES
            .iter()
            .copied()
            .map(|option| {
                let selected = option == current;
                let view = view.clone();
                let mut row = Button::list_row(option.label(), "")
                    .id(SharedString::from(format!("sched-gran-{}", option.label())))
                    .small()
                    .ghost()
                    .selected(selected)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(Payload::ScheduledTasks(mut next_grid)) =
                                this.session.document().object_payload(grid_id)
                                && next_grid.set_granularity(option)
                            {
                                let _ = this.session.exec(SetScheduledTasks {
                                    id: grid_id,
                                    scheduled_tasks: next_grid,
                                    coalesce: false,
                                });
                            }
                            this.scheduled.view_menu = None;
                            cx.notify();
                        });
                    })
                    .theme(theme.clone())
                    .density(density);
                if selected {
                    row = row.icon("check");
                }
                row.into_any_element()
            })
            .collect();

        Some(
            div()
                .absolute()
                .left(left)
                .top(top)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .width(menu_w)
                        .col()
                        .children(rows)
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element(),
        )
    }

    pub(super) fn scheduled_color_picker_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (grid_id, task_id) = self.scheduled.color_picker?;
        let Payload::ScheduledTasks(grid) = self.session.document().object_payload(grid_id)? else {
            return None;
        };
        let task = grid.task(task_id)?;
        let layout = scheduled_tasks_layout_for(&self.session, grid_id, &grid)?;
        if layout.zoom_collapsed {
            return None;
        }
        let row = layout.rows.iter().find(|r| r.task_id == task_id)?;
        let chip = row.color_chip_bounds;
        let screen = self.session.context().viewport().screen_size();
        let left = chip
            .origin
            .x
            .as_f32()
            .clamp(8.0, (screen.x - 280.0).max(8.0));
        let top = (chip.origin.y + chip.size.height + px(6.0))
            .as_f32()
            .clamp(8.0, (screen.y - 340.0).max(8.0));
        let view = cx.entity();
        let picker = ColorPicker::new(
            SharedString::from(format!(
                "scheduled-task-color-{}-{task_id}",
                grid_id.index()
            )),
            ui_color(task.color),
        )
        .inline_panel(true)
        .compact()
        .custom_colors(self.themes.custom_palette_colors())
        .on_add_color({
            let view = view.clone();
            move |color, _, cx| {
                view.update(cx, |this, cx| {
                    if this.themes.add_palette_color(color) {
                        cx.notify();
                    }
                });
            }
        })
        .on_remove_color({
            let view = view.clone();
            move |color, _, cx| {
                view.update(cx, |this, cx| {
                    if this.themes.remove_palette_color(color) {
                        cx.notify();
                    }
                });
            }
        })
        .theme(theme.clone())
        .density(density)
        .on_change(move |color, _, cx| {
            view.update(cx, |this, cx| {
                if let Some(Payload::ScheduledTasks(mut next_grid)) =
                    this.session.document().object_payload(grid_id)
                    && next_grid.set_task_color(task_id, core_rgba(color))
                {
                    let _ = this.session.exec(SetScheduledTasks {
                        id: grid_id,
                        scheduled_tasks: next_grid,
                        coalesce: true,
                    });
                    cx.notify();
                }
            });
        });

        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(picker)
                .into_any_element(),
        )
    }
}
