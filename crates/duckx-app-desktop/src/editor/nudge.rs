use std::collections::BTreeMap;

use duckx_core::{EditorMode, NudgeDistance, ObjectId, SetPath, Vec2, VectorPath};
use gpui::{Context, KeyDownEvent};

use super::{Cardinal, Editor, NudgeSelection, PathPointRef};

pub(super) struct PointNudgeBurst {
    id: ObjectId,
    points: Vec<PathPointRef>,
    history_len: usize,
}

pub(super) fn nudge_cardinal(key: &str) -> Option<Cardinal> {
    match key {
        "left" => Some(Cardinal::Left),
        "right" => Some(Cardinal::Right),
        "up" => Some(Cardinal::Up),
        "down" => Some(Cardinal::Down),
        _ => None,
    }
}

impl Editor {
    pub(super) fn handle_nudge_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.focus_keys_blocked() || self.drag.is_some() || self.polygon_pending.is_some() {
            return false;
        }
        let mods = &ev.keystroke.modifiers;
        if mods.alt || mods.function || mods.platform {
            return false;
        }
        let Some(cardinal) = nudge_cardinal(ev.keystroke.key.as_str()) else {
            return false;
        };
        if self.nudge_selected_points(cardinal, mods.control, mods.shift) {
            cx.notify();
            return true;
        }
        let result = self.session.exec(NudgeSelection {
            cardinal,
            control: mods.control,
            shift: mods.shift,
        });
        if result.is_done() {
            cx.notify();
            true
        } else {
            false
        }
    }

    fn nudge_selected_points(&mut self, cardinal: Cardinal, control: bool, shift: bool) -> bool {
        if self.session.context().mode() != EditorMode::EditPath || self.path_edit.points.is_empty()
        {
            return false;
        }
        let Some((id, mut path, transform)) = self.selected_path() else {
            return false;
        };
        let zoom = self.session.context().viewport().zoom();
        let step = NudgeDistance::from_modifiers(control, shift).screen_px() / zoom;
        let unit = cardinal.unit();
        let world = Vec2::new(unit.x * step, unit.y * step);
        if !offset_anchors(
            &mut path,
            &self.path_edit.points,
            transform.unmap_vector(world),
        ) {
            return true;
        }
        let continuing = self.path_edit.nudge_burst.as_ref().is_some_and(|burst| {
            burst.id == id
                && burst.points == self.path_edit.points
                && burst.history_len == self.session.history().len()
                && self.session.history().last_edit() == Some(duckx_core::CommittedEdit::Path)
        });
        if !continuing {
            self.session.break_text_burst();
        }
        let moved = self
            .session
            .exec(SetPath {
                id,
                path,
                coalesce: true,
            })
            .is_done();
        if moved {
            self.path_edit.nudge_burst = Some(PointNudgeBurst {
                id,
                points: self.path_edit.points.clone(),
                history_len: self.session.history().len(),
            });
        }
        true
    }
}

fn offset_anchors(path: &mut VectorPath, selected: &[PathPointRef], local: Vec2) -> bool {
    if local.x == 0.0 && local.y == 0.0 {
        return false;
    }
    let mut by_contour: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for point in selected {
        by_contour
            .entry(point.contour)
            .or_default()
            .push(point.index);
    }
    let mut any = false;
    for (contour, indexes) in by_contour {
        let mut points = path.contour_points(contour);
        let closed = path.contour_closed(contour);
        let mut changed = false;
        for index in indexes {
            if let Some(point) = points.get_mut(index) {
                point.anchor.x += local.x;
                point.anchor.y += local.y;
                changed = true;
            }
        }
        if changed && path.set_contour_points(contour, points, closed) {
            any = true;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::{nudge_cardinal, offset_anchors};
    use crate::editor::PathPointRef;
    use duckx_core::{
        AddObject, Cardinal, NewObject, OpResult, Payload, RenameObject, Session, SetPath,
        Transform2D, Vec2, VectorPath,
    };

    #[test]
    fn nudge_cardinal_maps_arrow_keys_only() {
        assert_eq!(nudge_cardinal("left"), Some(Cardinal::Left));
        assert_eq!(nudge_cardinal("right"), Some(Cardinal::Right));
        assert_eq!(nudge_cardinal("up"), Some(Cardinal::Up));
        assert_eq!(nudge_cardinal("down"), Some(Cardinal::Down));
        assert_eq!(nudge_cardinal("Left"), None);
        assert_eq!(nudge_cardinal("a"), None);
        assert_eq!(nudge_cardinal(""), None);
    }

    fn world_anchor(session: &Session, id: duckx_core::ObjectId, index: usize) -> Vec2 {
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("path");
        };
        let anchor = path.contour_points(0)[index].anchor;
        session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .map_point(anchor, path.size())
    }

    fn near(a: Vec2, b: Vec2) {
        assert!(
            (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3,
            "{a} != {b}"
        );
    }

    #[test]
    fn selected_anchors_move_on_screen_and_the_rest_stay() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 40.0, 0.0)),
            transform: Transform2D {
                scale: Vec2::new(2.0, 2.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add");
        };
        let stay_before = world_anchor(&session, id, 0);
        let move_before = world_anchor(&session, id, 1);
        let history_before = session.history().len();
        let selected = [PathPointRef {
            contour: 0,
            index: 1,
        }];

        for _ in 0..2 {
            let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
                panic!("path");
            };
            let transform = session.document().object(id).unwrap().transform();
            let local = transform.unmap_vector(Vec2::new(10.0, 0.0));
            assert!(offset_anchors(&mut path, &selected, local));
            assert!(
                session
                    .exec(SetPath {
                        id,
                        path,
                        coalesce: true,
                    })
                    .is_done()
            );
        }

        near(
            world_anchor(&session, id, 1),
            Vec2::new(move_before.x + 20.0, move_before.y),
        );
        near(world_anchor(&session, id, 0), stay_before);
        assert_eq!(session.history().len(), history_before + 1);

        assert!(
            session
                .exec(RenameObject {
                    id,
                    name: "renamed".into(),
                })
                .is_done()
        );
        assert!(session.undo());
        assert!(session.history().can_redo());
        let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
            panic!("path");
        };
        let transform = session.document().object(id).unwrap().transform();
        offset_anchors(
            &mut path,
            &selected,
            transform.unmap_vector(Vec2::new(10.0, 0.0)),
        );
        assert!(
            session
                .exec(SetPath {
                    id,
                    path,
                    coalesce: true,
                })
                .is_done()
        );
        assert!(!session.history().can_redo());
        near(
            world_anchor(&session, id, 1),
            Vec2::new(move_before.x + 30.0, move_before.y),
        );
        assert!(session.undo());
        near(
            world_anchor(&session, id, 1),
            Vec2::new(move_before.x + 20.0, move_before.y),
        );
        assert!(session.undo());
        near(world_anchor(&session, id, 1), move_before);
        near(world_anchor(&session, id, 0), stay_before);
    }
}
