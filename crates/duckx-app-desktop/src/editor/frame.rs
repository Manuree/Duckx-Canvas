//! Frame membership prompts. A frame never adopts objects just because they overlap.

use std::collections::HashSet;

use super::*;

impl Editor {
    pub(super) fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.session.active_modal();
        if kind.is_some() {
            let _ = self.session.modal_confirm();
        }
        if kind == Some(ModalKind::Translate) {
            self.offer_frame_join(window, cx);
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
                    .unwrap_or_else(|| "Frame".to_string());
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
            let Some(Payload::Frame(mut frame)) = self.session.document().object_payload(id)
            else {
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
}

fn next_frame_name(document: &duckx_core::Document) -> String {
    for n in 1..10_000 {
        let name = format!("Frame {n}");
        let taken = document
            .iter_objects()
            .any(|(_, object)| object.name() == name);
        if !taken {
            return name;
        }
    }
    format!("Frame {}", document.object_count() + 1)
}
