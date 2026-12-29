//! Frame membership prompts. A frame never adopts objects just because they overlap.

use std::collections::HashSet;

use gpui_duckx::TextSize;

use super::*;
use crate::project::TextPaint;

impl Editor {
    pub(super) fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.session.active_modal();
        if kind == Some(ModalKind::Translate) {
            if let Some(cid) = self.drag_splice_wire() {
                let _ = self.session.modal_confirm_on_wire(cid);
                self.nodes.hovered_wire = None;
            } else {
                let _ = self.session.modal_confirm();
            }
            self.offer_frame_join(window, cx);
        } else if kind.is_some() {
            let _ = self.session.modal_confirm();
        }
    }

    /// After a move, detach objects that left their frame and ask before joining a new one.
    pub(super) fn offer_frame_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected: Vec<ObjectId> = self.session.selection().iter().collect();
        let moved_frames: HashSet<ObjectId> = selected
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    self.session.document().object_payload(*id),
                    Some(Payload::Frame(_))
                )
            })
            .collect();
        let mut detach = Vec::new();
        let mut objects = Vec::new();
        let mut frames = Vec::new();
        for id in selected {
            if moved_frames.contains(&id) {
                continue;
            }
            let parent = self
                .session
                .document()
                .object(id)
                .and_then(|object| object.parent())
                .filter(|parent| {
                    matches!(
                        self.session.document().object_payload(*parent),
                        Some(Payload::Frame(_))
                    )
                });
            if parent.is_some_and(|parent| moved_frames.contains(&parent)) {
                continue;
            }
            let inside = frames_fully_containing(self.session.document(), id);
            if let Some(parent) = parent
                && !inside.contains(&parent)
            {
                detach.push((id, None));
            }
            let mut joined = false;
            for frame_id in inside {
                if Some(frame_id) == parent || moved_frames.contains(&frame_id) {
                    continue;
                }
                if !frames.contains(&frame_id) {
                    frames.push(frame_id);
                }
                joined = true;
            }
            if joined {
                objects.push(id);
            }
        }
        if !detach.is_empty() {
            let _ = self.session.exec(SetParents { changes: detach });
        }
        if objects.is_empty() || frames.is_empty() {
            return;
        }
        self.frame_join_epoch = self.frame_join_epoch.wrapping_add(1);
        let epoch = self.frame_join_epoch;
        let frames = frames
            .into_iter()
            .map(|id| {
                let name = self
                    .session
                    .document()
                    .object(id)
                    .map(|object| object.name().trim().to_string())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| "Container".to_string());
                (id, name)
            })
            .collect();
        self.ask_frame_join(epoch, objects, frames, 0, window, cx);
    }

    /// One OS yes/no per candidate frame, front-most first. Yes parents whoever is still inside.
    fn ask_frame_join(
        &mut self,
        epoch: u64,
        objects: Vec<ObjectId>,
        frames: Vec<(ObjectId, String)>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= frames.len() || objects.is_empty() || self.frame_join_epoch != epoch {
            return;
        }
        let title = format!("Add to {}?", frames[index].1);
        let rx = self.show_dialog(
            DialogSpec::new(title)
                .level(DialogLevel::Question)
                .button(DialogButton::primary("Yes"))
                .button(DialogButton::cancel("No"))
                .default_button(0)
                .cancel_button(1),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(1);
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_join_epoch != epoch {
                    return;
                }
                let pending = if answer == 0 {
                    let frame_id = frames[index].0;
                    let mut rest = Vec::new();
                    let mut changes = Vec::new();
                    for id in objects {
                        if frames_fully_containing(this.session.document(), id).contains(&frame_id)
                        {
                            changes.push((id, Some(frame_id)));
                        } else {
                            rest.push(id);
                        }
                    }
                    if !changes.is_empty() {
                        let _ = this.session.exec(SetParents { changes });
                    }
                    rest
                } else {
                    objects
                };
                if !pending.is_empty() && index + 1 < frames.len() {
                    this.ask_frame_join(epoch, pending, frames, index + 1, window, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn add_frame_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let name = next_frame_name(self.session.document());
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Frame(CanvasFrame::new(width, height)),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        self.session.set_mode(EditorMode::Object);
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(crate) fn edit_active_frame(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut CanvasFrame),
    ) {
        let Some(active) = self.session.context().selection().active() else {
            return;
        };
        let ids = self
            .uniform_selected_ids(|payload| matches!(payload, Payload::Frame(_)))
            .unwrap_or_else(|| vec![active]);
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::Frame(mut frame)) = self.session.document().object_payload(id) else {
                continue;
            };
            let before = frame.clone();
            mutate(&mut frame);
            if frame != before {
                updates.push((id, Payload::Frame(frame)));
            }
        }
        self.commit_style_updates(updates, true, cx);
    }

    pub(crate) fn frame_labels_stage_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.session.isolated_group().is_some() {
            return None;
        }
        let document = self.session.document();
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom();
        let mut frame_ids: Vec<ObjectId> = document
            .query_viewport(viewport.world_bounds())
            .into_iter()
            .filter(|id| matches!(document.object_payload_ref(*id), Some(Payload::Frame(_))))
            .collect();
        if frame_ids.is_empty() {
            return None;
        }
        frame_ids.sort_by_key(|id| {
            let z = document
                .object(*id)
                .map(|object| object.z_index())
                .unwrap_or(0);
            (z, id.index(), id.generation())
        });

        let scaled_theme = if (zoom - 1.0).abs() > 1e-4 {
            theme.scaled(zoom)
        } else {
            theme.clone()
        };
        let pill_shadow = Button::chrome_shadow(&scaled_theme);
        let interactive = matches!(
            self.session.context().tool(),
            ToolKind::Select | ToolKind::Node
        ) && self.drag.is_none()
            && self.session.active_modal().is_none();
        let view = cx.entity();
        let mut chips = Vec::new();

        for id in frame_ids {
            let Some(object) = document.object(id) else {
                continue;
            };
            let Some(bounds) = project_bounds(&self.session, id) else {
                continue;
            };
            let Some(layout) = frame_label_layout(bounds, theme, density, zoom) else {
                continue;
            };

            let editing = self.inline_edit.target == Some(EditTarget::FrameName(id));
            let mut pill = Frame::small()
                .row()
                .align_center()
                .overflow_hidden()
                .height(layout.height)
                .fill(scaled_theme.button_bg())
                .border_color(if editing {
                    scaled_theme.accent
                } else {
                    scaled_theme.button.border_idle
                })
                .theme(scaled_theme.clone())
                .density(density);
            if let Some(shadows) = pill_shadow.clone() {
                pill = pill.shadows(shadows);
            }

            if editing {
                pill = pill.width(frame_label_edit_width(&layout, zoom));
            } else {
                let trimmed = object.name().trim();
                let display_name = if trimmed.is_empty() {
                    "Container".to_string()
                } else {
                    trimmed.to_string()
                };
                pill = pill.max_width(layout.max_width).child(
                    div()
                        .h_full()
                        .px(px(layout.text_pad_x))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .child(
                            UiText::new(display_name)
                                .xs()
                                .medium()
                                .color(scaled_theme.button.idle_fg)
                                .truncate()
                                .theme(scaled_theme.clone()),
                        ),
                );
            }

            let mut wrapper = div()
                .id(SharedString::from(format!(
                    "canvas-frame-label-{}",
                    id.index()
                )))
                .absolute()
                .left(layout.origin.x)
                .top(layout.origin.y)
                .child(pill);

            if editing {
                wrapper = wrapper.on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                });
            } else if interactive {
                let view = view.clone();
                wrapper = wrapper.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    move |event: &gpui::MouseDownEvent, window, cx| {
                        if event.click_count >= 2 {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                this.begin_frame_name_edit(id, window, cx);
                            });
                        }
                    },
                );
            }

            chips.push(wrapper);
        }

        if chips.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .children(chips)
                .into_any_element(),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameLabelLayout {
    pub(crate) origin: Point<Pixels>,
    pub(crate) max_width: Pixels,
    pub(crate) height: Pixels,
    pub(crate) pad: f32,
    pub(crate) text_pad_x: f32,
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
}

fn scaled_theme_for_zoom(theme: &Theme, zoom: f32) -> Theme {
    if (zoom - 1.0).abs() > 1e-4 {
        theme.scaled(zoom)
    } else {
        theme.clone()
    }
}

pub(crate) fn frame_label_layout(
    bounds: Bounds<Pixels>,
    theme: &Theme,
    density: Density,
    zoom: f32,
) -> Option<FrameLabelLayout> {
    let scaled = scaled_theme_for_zoom(theme, zoom);
    let sizes = scaled.control_sizes(density);
    let height = sizes.button_sm;
    let text_pad_x = sizes.inset_x_compact;
    let pad = scaled.frame.padding(FrameTier::Small);
    let inset = scaled.frame.padding(FrameTier::Large).max(4.0 * zoom);
    let font_size = scaled.typography.size(TextSize::Xs);
    let line_height = (font_size * 1.38).max(1.0);
    let max_width = bounds.size.width.as_f32() - inset * 2.0;
    if height < 6.0
        || max_width < 24.0 * zoom.min(1.0)
        || bounds.size.height.as_f32() < height + inset
    {
        return None;
    }
    Some(FrameLabelLayout {
        origin: point(bounds.origin.x + px(inset), bounds.origin.y + px(inset)),
        max_width: px(max_width),
        height: px(height),
        pad,
        text_pad_x,
        font_size,
        line_height,
    })
}

fn frame_label_edit_width(layout: &FrameLabelLayout, zoom: f32) -> Pixels {
    let max_w = layout.max_width.as_f32();
    px(max_w.min(220.0 * zoom).max(max_w.min(96.0 * zoom)))
}

pub(crate) fn frame_name_edit_spec(
    bounds: Bounds<Pixels>,
    theme: &Theme,
    density: Density,
    zoom: f32,
) -> Option<(Bounds<Pixels>, TextPaint)> {
    let layout = frame_label_layout(bounds, theme, density, zoom)?;
    let scaled = scaled_theme_for_zoom(theme, zoom);
    let edit_w = frame_label_edit_width(&layout, zoom);
    let chrome = 1.0 + layout.pad;
    let inner_h = (layout.height.as_f32() - chrome * 2.0).max(1.0);
    let padding_y = ((inner_h - layout.line_height) * 0.5).max(0.0);
    let inner = Bounds {
        origin: point(layout.origin.x + px(chrome), layout.origin.y + px(chrome)),
        size: size(px((edit_w.as_f32() - chrome * 2.0).max(1.0)), px(inner_h)),
    };
    let paint = TextPaint {
        font_family: UI_FONT_FAMILY.into(),
        font_size: px(layout.font_size),
        line_height: px(layout.line_height),
        color: to_hsla(scaled.button.idle_fg),
        weight: 500.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(layout.text_pad_x),
        padding_y: px(padding_y),
        spans: Vec::new(),
    };
    Some((inner, paint))
}

fn next_frame_name(document: &duckx_core::Document) -> String {
    for n in 1..10_000 {
        let name = format!("Container {n}");
        let taken = document
            .iter_objects()
            .any(|(_, object)| object.name() == name);
        if !taken {
            return name;
        }
    }
    format!("Container {}", document.object_count() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_label_layout_skips_tiny_frames() {
        let theme = Theme::duckx_light();
        let tiny = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(30.0), px(18.0)),
        };
        assert!(frame_label_layout(tiny, &theme, Density::Desktop, 1.0).is_none());

        let narrow = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(28.0), px(120.0)),
        };
        assert!(frame_label_layout(narrow, &theme, Density::Desktop, 1.0).is_none());
    }

    #[test]
    fn frame_label_matches_small_pill_at_unity_zoom_and_scales_proportionally() {
        let theme = Theme::duckx_light();
        let bounds = Bounds {
            origin: point(px(100.0), px(80.0)),
            size: size(px(360.0), px(240.0)),
        };
        let layout_1x =
            frame_label_layout(bounds, &theme, Density::Desktop, 1.0).expect("1x layout");
        let desktop = Density::Desktop.sizes();
        assert_eq!(layout_1x.height, px(desktop.button_sm));
        assert_eq!(layout_1x.text_pad_x, desktop.inset_x_compact);
        assert_eq!(layout_1x.font_size, theme.typography.size(TextSize::Xs));

        let bounds_2x = Bounds {
            origin: point(px(200.0), px(160.0)),
            size: size(px(720.0), px(480.0)),
        };
        let layout_2x =
            frame_label_layout(bounds_2x, &theme, Density::Desktop, 2.0).expect("2x layout");
        assert!((layout_2x.height.as_f32() - desktop.button_sm * 2.0).abs() < 1e-3);
        assert!((layout_2x.text_pad_x - desktop.inset_x_compact * 2.0).abs() < 1e-3);
        assert!((layout_2x.font_size - theme.typography.size(TextSize::Xs) * 2.0).abs() < 1e-3);
    }

    #[test]
    fn frame_name_edit_spec_stays_inside_small_pill() {
        let theme = Theme::duckx_light();
        let bounds = Bounds {
            origin: point(px(100.0), px(80.0)),
            size: size(px(360.0), px(240.0)),
        };
        let layout = frame_label_layout(bounds, &theme, Density::Desktop, 1.0)
            .expect("layout for standard frame");
        let pill_w = frame_label_edit_width(&layout, 1.0);
        let (inner, paint) =
            frame_name_edit_spec(bounds, &theme, Density::Desktop, 1.0).expect("edit spec");

        assert!(inner.origin.x > layout.origin.x);
        assert!(inner.origin.y > layout.origin.y);
        assert!(inner.origin.x + inner.size.width < layout.origin.x + pill_w);
        assert!(inner.origin.y + inner.size.height < layout.origin.y + layout.height);
        assert_eq!(paint.padding_x, px(layout.text_pad_x));
    }
}
