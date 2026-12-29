//! Bottom-left Align & Distribute popover and canvas Key Object highlight overlay.

use duckx_core::{
    AlignKind, AlignObjects, AlignTarget, DistributeKind, DistributeObjects, EditorMode, ObjectId,
    Payload, Transform2D, Vec2, can_align_selection, can_distribute_selection, common_parent_frame,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled, Window,
    canvas, div, point, px,
};
use gpui_duckx::{
    Button, Column, Density, Divider, Icon, Popover, PopoverPlacement, Row, Text as UiText, Theme,
    desktop::selection::box_corners, to_hsla,
};

use crate::project::{line_screen_endpoints, place_box};

use super::Editor;

#[derive(Default)]
pub(crate) struct AlignUiState {
    pub popover_open: bool,
    pub prefer_frame: bool,
}

impl AlignUiState {
    pub fn close_popovers(&mut self) {
        self.popover_open = false;
    }
}

fn short_object_label(editor: &Editor, id: ObjectId, fallback: &str) -> String {
    let raw = editor
        .session
        .document()
        .object(id)
        .map(|obj| obj.name().trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback);
    let mut chars = raw.chars();
    let head: String = chars.by_ref().take(18).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

impl Editor {
    /// Bottom-left island controls (`[W] lock [H]` dimensions + Align & Distribute trigger).
    pub(crate) fn bottom_left_controls(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dimensions = self.dimension_control(theme, density, cx);
        let align = self.align_control(theme, density, cx);
        match (dimensions, align) {
            (None, None) => None,
            (Some(dims), None) => Some(dims),
            (None, Some(align)) => Some(align),
            (Some(dims), Some(align)) => Some(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(dims)
                    .child(align)
                    .into_any_element(),
            ),
        }
    }

    fn align_common_frame(&self) -> Option<ObjectId> {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        common_parent_frame(self.session.document(), &ids)
    }

    fn align_effective_target(&self) -> AlignTarget {
        if let Some(key_id) = self.session.selection().key() {
            return AlignTarget::KeyObject(key_id);
        }
        if self.session.selection().len() == 1 {
            return AlignTarget::ParentFrame;
        }
        if self.align.prefer_frame && self.align_common_frame().is_some() {
            return AlignTarget::ParentFrame;
        }
        AlignTarget::Selection
    }

    /// Bottom-left Align & Distribute button + popover, rendered next to [`Self::dimension_control`].
    pub(crate) fn align_control(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mode = self.session.context().mode();
        if mode == EditorMode::EditPath {
            return self.path_points_align_control(theme, density, cx);
        }
        if mode != EditorMode::Object {
            return None;
        }
        let selection = self.session.selection();
        let target = self.align_effective_target();
        if !can_align_selection(self.session.document(), selection, target) {
            return None;
        }

        let view = cx.entity();
        let open = self.align.popover_open;
        let key_id = selection.key();
        let common_frame = self.align_common_frame();
        let multi = selection.len() >= 2;
        let can_distribute = can_distribute_selection(self.session.document(), selection);

        let tooltip_desc: String = if let Some(kid) = key_id {
            format!("Align to Key: {}", short_object_label(self, kid, "Object"))
        } else if let Some(fid) = common_frame
            && (!multi || self.align.prefer_frame)
        {
            format!("Align to Container: {}", short_object_label(self, fid, "Container"))
        } else {
            "Click a selected object again to set Key Object".to_string()
        };

        let trigger = Button::icon_square("layout-align-center")
            .id("canvas-align")
            .small()
            .selected(open || key_id.is_some())
            .tooltip("Align & Distribute")
            .tooltip_description(tooltip_desc)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.align.popover_open = !this.align.popover_open;
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let header = if let Some(kid) = key_id {
            let label = format!("Key: {}", short_object_label(self, kid, "Object"));
            Row::new()
                .gap_small()
                .justify_between()
                .fill()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(Icon::new("key").size(px(12.0)).theme(theme.clone()))
                        .child(UiText::new(label).xs().primary().theme(theme.clone())),
                )
                .child(
                    Button::icon_square("x")
                        .id("align-clear-key")
                        .small()
                        .tooltip("Clear Key Object")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.session.set_key_object(None) {
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element()
        } else if let Some(fid) = common_frame
            && (!multi || self.align.prefer_frame)
        {
            let label = format!("Container: {}", short_object_label(self, fid, "Container"));
            let text = if multi {
                UiText::new(label).xs().primary().theme(theme.clone())
            } else {
                UiText::new(label).xs().muted().theme(theme.clone())
            };
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(Icon::new("package").size(px(12.0)).theme(theme.clone()))
                .child(text)
                .into_any_element()
        } else {
            UiText::new("Selection · click item for key")
                .xs()
                .muted()
                .theme(theme.clone())
                .into_any_element()
        };

        let align_btn =
            |id: &'static str, icon: &'static str, tip: &'static str, kind: AlignKind| {
                let view = view.clone();
                Button::icon_square(icon)
                    .id(id)
                    .small()
                    .tooltip(tip)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| this.run_align(kind, cx));
                    })
                    .theme(theme.clone())
                    .density(density)
            };

        let divider_h = px(density.sizes().button_sm);
        let align_row = Row::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(align_btn(
                "align-left",
                "layout-align-left",
                "Align Left",
                AlignKind::Left,
            ))
            .child(align_btn(
                "align-center-h",
                "layout-align-center",
                "Align Horizontal Centers",
                AlignKind::CenterH,
            ))
            .child(align_btn(
                "align-right",
                "layout-align-right",
                "Align Right",
                AlignKind::Right,
            ))
            .child(Divider::vertical().length(divider_h).theme(theme.clone()))
            .child(align_btn(
                "align-top",
                "layout-align-top",
                "Align Top",
                AlignKind::Top,
            ))
            .child(align_btn(
                "align-center-v",
                "layout-align-middle",
                "Align Vertical Centers",
                AlignKind::CenterV,
            ))
            .child(align_btn(
                "align-bottom",
                "layout-align-bottom",
                "Align Bottom",
                AlignKind::Bottom,
            ));

        let dist_btn =
            |id: &'static str, icon: &'static str, tip: &'static str, kind: DistributeKind| {
                let view = view.clone();
                Button::icon_square(icon)
                    .id(id)
                    .small()
                    .disabled(!can_distribute)
                    .tooltip(tip)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| this.run_distribute(kind, cx));
                    })
                    .theme(theme.clone())
                    .density(density)
            };

        let mut bottom_row = Row::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(dist_btn(
                "distribute-h",
                "layout-distribute-horizontal",
                "Distribute Horizontal Spacing",
                DistributeKind::Horizontal,
            ))
            .child(dist_btn(
                "distribute-v",
                "layout-distribute-vertical",
                "Distribute Vertical Spacing",
                DistributeKind::Vertical,
            ));

        if multi && common_frame.is_some() && key_id.is_none() {
            let prefer_frame = self.align.prefer_frame;
            bottom_row = bottom_row
                .child(Divider::vertical().length(divider_h).theme(theme.clone()))
                .child(
                    Button::icon_square("package")
                        .id("align-to-frame-toggle")
                        .small()
                        .selected(prefer_frame)
                        .tooltip("Align to Parent Frame")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.align.prefer_frame = !this.align.prefer_frame;
                                    cx.notify();
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                );
        }

        let body = Column::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(header)
            .child(align_row)
            .child(bottom_row);

        Some(
            Popover::new("canvas-align-popover")
                .open(open)
                .placement(PopoverPlacement::TopLeft)
                .trigger(trigger)
                .on_close({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            if this.align.popover_open {
                                this.align.popover_open = false;
                                cx.notify();
                            }
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    fn run_align(&mut self, kind: AlignKind, cx: &mut Context<Self>) {
        let target = self.align_effective_target();
        if self.session.exec(AlignObjects { kind, target }).is_done() {
            cx.notify();
        }
    }

    fn run_distribute(&mut self, kind: DistributeKind, cx: &mut Context<Self>) {
        if self.session.exec(DistributeObjects { kind }).is_done() {
            cx.notify();
        }
    }

    fn path_points_align_control(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.selected_path()?;
        let count = self.path_edit.points.len();
        if count < 2 {
            return None;
        }
        let view = cx.entity();
        let open = self.align.popover_open;
        let can_distribute = count >= 3;
        let key_point = self
            .path_edit
            .key_point
            .filter(|kp| self.path_edit.points.contains(kp));

        let tooltip_desc = if key_point.is_some() {
            "Align to Key Point".to_string()
        } else {
            "Click a selected point again to set Key Point".to_string()
        };

        let trigger = Button::icon_square("layout-align-center")
            .id("canvas-align")
            .small()
            .selected(open || key_point.is_some())
            .tooltip("Align & Distribute Points")
            .tooltip_description(tooltip_desc)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.align.popover_open = !this.align.popover_open;
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let header = if let Some(kp) = key_point {
            let label = format!("Key: Point {}", kp.index + 1);
            Row::new()
                .gap_small()
                .justify_between()
                .fill()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(Icon::new("key").size(px(12.0)).theme(theme.clone()))
                        .child(UiText::new(label).xs().primary().theme(theme.clone())),
                )
                .child(
                    Button::icon_square("x")
                        .id("align-pts-clear-key")
                        .small()
                        .tooltip("Clear Key Point")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.path_edit.key_point.take().is_some() {
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element()
        } else {
            UiText::new(format!("{count} points · click point for key"))
                .xs()
                .muted()
                .theme(theme.clone())
                .into_any_element()
        };

        let align_btn =
            |id: &'static str, icon: &'static str, tip: &'static str, kind: AlignKind| {
                let view = view.clone();
                Button::icon_square(icon)
                    .id(id)
                    .small()
                    .tooltip(tip)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| this.align_selected_path_points(kind, cx));
                    })
                    .theme(theme.clone())
                    .density(density)
            };

        let divider_h = px(density.sizes().button_sm);
        let align_row = Row::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(align_btn(
                "align-pts-left",
                "layout-align-left",
                "Align Left",
                AlignKind::Left,
            ))
            .child(align_btn(
                "align-pts-center-h",
                "layout-align-center",
                "Align Horizontal Centers",
                AlignKind::CenterH,
            ))
            .child(align_btn(
                "align-pts-right",
                "layout-align-right",
                "Align Right",
                AlignKind::Right,
            ))
            .child(Divider::vertical().length(divider_h).theme(theme.clone()))
            .child(align_btn(
                "align-pts-top",
                "layout-align-top",
                "Align Top",
                AlignKind::Top,
            ))
            .child(align_btn(
                "align-pts-center-v",
                "layout-align-middle",
                "Align Vertical Centers",
                AlignKind::CenterV,
            ))
            .child(align_btn(
                "align-pts-bottom",
                "layout-align-bottom",
                "Align Bottom",
                AlignKind::Bottom,
            ));

        let dist_btn =
            |id: &'static str, icon: &'static str, tip: &'static str, kind: DistributeKind| {
                let view = view.clone();
                Button::icon_square(icon)
                    .id(id)
                    .small()
                    .disabled(!can_distribute)
                    .tooltip(tip)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.distribute_selected_path_points(kind, cx)
                        });
                    })
                    .theme(theme.clone())
                    .density(density)
            };

        let bottom_row = Row::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(dist_btn(
                "distribute-pts-h",
                "layout-distribute-horizontal",
                "Distribute Horizontal Spacing",
                DistributeKind::Horizontal,
            ))
            .child(dist_btn(
                "distribute-pts-v",
                "layout-distribute-vertical",
                "Distribute Vertical Spacing",
                DistributeKind::Vertical,
            ));

        let body = Column::new()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(header)
            .child(align_row)
            .child(bottom_row);

        Some(
            Popover::new("canvas-align-popover")
                .open(open)
                .placement(PopoverPlacement::TopLeft)
                .trigger(trigger)
                .on_close({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            if this.align.popover_open {
                                this.align.popover_open = false;
                                cx.notify();
                            }
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    /// Bold stage overlay highlighting the active Key Object during multi-selection.
    pub(crate) fn key_object_overlay_layer(&self, theme: &Theme) -> Option<AnyElement> {
        if self.session.context().mode() != EditorMode::Object || self.session.selection().len() < 2
        {
            return None;
        }
        let key_id = self.session.selection().key()?;
        let object = self.session.document().object(key_id)?;
        let payload = self.session.document().object_payload(key_id)?;
        let viewport = self.session.context().viewport();

        let halo_color = to_hsla(theme.handle.handle_border);
        let accent_color = to_hsla(theme.handle.handle_color);
        let inner_w = (theme.handle.selection_width + 1.5).max(3.0);
        let outer_w = (theme.handle.selection_width + 3.0).max(4.5);

        enum KeyShape {
            Quad([Point<Pixels>; 4]),
            Line(Point<Pixels>, Point<Pixels>),
        }

        let shape = match &payload {
            Payload::Line(line) => {
                let (s, e) = line_screen_endpoints(viewport, object.transform(), line);
                KeyShape::Line(s, e)
            }
            _ => {
                let placed = if let Some(frame) = self.session.group_selection_frame(key_id) {
                    let transform = Transform2D {
                        translation: Vec2::new(
                            frame.center.x - frame.size.x * 0.5,
                            frame.center.y - frame.size.y * 0.5,
                        ),
                        rotation: frame.rotation,
                        scale: Vec2::new(1.0, 1.0),
                    };
                    place_box(viewport, transform, frame.size)
                } else {
                    place_box(viewport, object.transform(), payload.size())
                };
                let corners = box_corners(
                    placed.size.width,
                    placed.size.height,
                    placed.rotation_degrees,
                )
                .map(|c| point(placed.origin.x + c.x, placed.origin.y + c.y));
                KeyShape::Quad(corners)
            }
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window: &mut Window, _| {
                            let o = bounds.origin;
                            match shape {
                                KeyShape::Quad(corners) => {
                                    for (width, color) in
                                        [(outer_w, halo_color), (inner_w, accent_color)]
                                    {
                                        let mut pb = PathBuilder::stroke(px(width));
                                        pb.move_to(point(o.x + corners[0].x, o.y + corners[0].y));
                                        pb.line_to(point(o.x + corners[1].x, o.y + corners[1].y));
                                        pb.line_to(point(o.x + corners[2].x, o.y + corners[2].y));
                                        pb.line_to(point(o.x + corners[3].x, o.y + corners[3].y));
                                        pb.close();
                                        if let Ok(path) = pb.build() {
                                            window.paint_path(path, color);
                                        }
                                    }
                                }
                                KeyShape::Line(start, end) => {
                                    for (width, color) in
                                        [(outer_w, halo_color), (inner_w, accent_color)]
                                    {
                                        let mut pb = PathBuilder::stroke(px(width));
                                        pb.move_to(point(o.x + start.x, o.y + start.y));
                                        pb.line_to(point(o.x + end.x, o.y + end.y));
                                        if let Ok(path) = pb.build() {
                                            window.paint_path(path, color);
                                        }
                                    }
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }
}
