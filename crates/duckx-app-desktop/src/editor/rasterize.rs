//! Context-menu Rasterize tool: composites selected images, vectors, text,
//! comic grids, and Clip Groups into a new bitmap image object on a background
//! thread.
//!
//! Hold Shift when choosing a format to replace the selection in place instead
//! of creating a copy beside it.

use std::sync::OnceLock;
use std::thread;

use duckx_render::{
    RasterFormat, RasterOutput, RasterTextFont, collect_document_raster_items, rasterize_items,
    rasterize_output_name, resolve_rasterize_ids,
};
use gpui::{App, AssetSource};
use gpui_duckx::{FilesystemAssets, MONO_FONT_DIR, UI_FONT_DIR};

use super::*;

const RASTERIZE_OUTPUT_GAP: f32 = 24.0;

struct PendingRasterize {
    generation: u64,
    format: RasterFormat,
    name: String,
    parent: Option<ObjectId>,
    /// When set, the finished bitmap replaces these objects instead of copying.
    replace_ids: Option<Vec<ObjectId>>,
    receiver: mpsc::Receiver<Result<RasterOutput, String>>,
}

#[derive(Default)]
pub(super) struct RasterizeRuntime {
    jobs: Vec<PendingRasterize>,
    generation: u64,
    pump: bool,
}

impl RasterizeRuntime {
    pub(super) fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.jobs.clear();
    }
}

fn collect_font_dir(source: &dyn AssetSource, dir: &str, out: &mut Vec<RasterTextFont>) {
    let mut paths = source.list(dir).unwrap_or_default();
    paths.sort();
    paths.dedup();
    for path in paths {
        let lower = path.as_ref().to_ascii_lowercase();
        if (lower.ends_with(".ttf") || lower.ends_with(".otf"))
            && let Ok(Some(bytes)) = source.load(path.as_ref())
        {
            out.push(bytes.into_owned());
        }
    }
}

static BUNDLED_FONTS: OnceLock<Vec<RasterTextFont>> = OnceLock::new();

pub(super) fn collect_bundled_fonts(cx: &App) -> &'static [RasterTextFont] {
    BUNDLED_FONTS
        .get_or_init(|| {
            let mut fonts = Vec::new();
            let app_source = cx.asset_source();
            collect_font_dir(app_source.as_ref(), UI_FONT_DIR, &mut fonts);
            collect_font_dir(app_source.as_ref(), MONO_FONT_DIR, &mut fonts);
            if fonts.is_empty() {
                let fs = FilesystemAssets::discover();
                collect_font_dir(&fs, UI_FONT_DIR, &mut fonts);
                collect_font_dir(&fs, MONO_FONT_DIR, &mut fonts);
            }
            fonts
        })
        .as_slice()
}

impl Editor {
    /// Selected object IDs eligible for rasterization, ordered back-to-front.
    ///
    /// Clip Group children are folded into their parent so multi-object
    /// Rasterize never emits a bare mask path beside an unclipped image.
    pub(super) fn selected_rasterizable_ids(&self) -> Vec<ObjectId> {
        resolve_rasterize_ids(self.session.document(), self.session.selection().iter())
    }

    pub(crate) fn rasterize_selection(
        &mut self,
        format: RasterFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        let replace = window.modifiers().shift;
        let ids = self.selected_rasterizable_ids();
        if ids.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "Select an image, shape, text, vector, comic grid, or group to rasterize",
                cx,
            );
            return;
        }

        let fallback_fill = self.fallback_path_fill();
        let collected = match collect_document_raster_items(
            self.session.document(),
            &ids,
            fallback_fill,
            UI_FONT_FAMILY,
            |asset| self.images.decoded(asset).cloned(),
        ) {
            Ok(collected) => collected,
            Err(message) => {
                self.show_toast(SnackbarKind::Error, message, cx);
                return;
            }
        };

        if collected.items.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "Nothing rasterizable in this selection",
                cx,
            );
            return;
        }

        let name_refs: Vec<&str> = collected.names.iter().map(String::as_str).collect();
        let name = rasterize_output_name(&name_refs, format);
        let parent = collected.common_parent;
        let replace_ids = replace.then(|| ids.clone());
        let extra_fonts: &[RasterTextFont] = if collected.has_text {
            collect_bundled_fonts(cx)
        } else {
            &[]
        };
        let items = collected.items;
        let generation = self.rasterize.generation;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(rasterize_items(&items, format, extra_fonts));
        });
        self.rasterize.jobs.push(PendingRasterize {
            generation,
            format,
            name,
            parent,
            replace_ids,
            receiver: rx,
        });
        self.ensure_rasterize_pump(window, cx);
        cx.notify();
    }

    fn ensure_rasterize_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rasterize.pump {
            return;
        }
        self.rasterize.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_rasterize(cx);
                        if this.rasterize.jobs.is_empty() {
                            this.rasterize.pump = false;
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(true);
                if stop {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_rasterize(&mut self, cx: &mut Context<Self>) {
        if self.session.active_modal().is_some() {
            return;
        }
        let current_gen = self.rasterize.generation;
        let mut index = 0;
        let mut changed = false;
        while index < self.rasterize.jobs.len() {
            let job = &self.rasterize.jobs[index];
            match job.receiver.try_recv() {
                Ok(result) => {
                    let finished = self.rasterize.jobs.remove(index);
                    changed = true;
                    if finished.generation != current_gen {
                        continue;
                    }
                    match result {
                        Ok(output) => {
                            let width = output.world_bounds.width().max(1.0);
                            let height = output.world_bounds.height().max(1.0);
                            let replace = finished.replace_ids.is_some();
                            let transform = if replace {
                                Transform2D {
                                    translation: Vec2::new(
                                        output.world_bounds.min.x,
                                        output.world_bounds.min.y,
                                    ),
                                    rotation: 0.0,
                                    scale: Vec2::new(1.0, 1.0),
                                }
                            } else {
                                Transform2D {
                                    translation: Vec2::new(
                                        output.world_bounds.max.x + RASTERIZE_OUTPUT_GAP,
                                        output.world_bounds.min.y,
                                    ),
                                    rotation: 0.0,
                                    scale: Vec2::new(1.0, 1.0),
                                }
                            };
                            let ok = if let Some(remove_ids) = finished.replace_ids {
                                self.session
                                    .exec(ReplaceObjectsWithImage {
                                        name: finished.name,
                                        width,
                                        height,
                                        bytes: output.encoded_bytes,
                                        transform,
                                        parent: finished.parent,
                                        remove_ids,
                                    })
                                    .is_done()
                            } else {
                                self.session
                                    .exec(AddObject {
                                        name: finished.name,
                                        object: NewObject::Image {
                                            width,
                                            height,
                                            bytes: output.encoded_bytes,
                                        },
                                        transform,
                                        parent: finished.parent,
                                    })
                                    .is_done()
                            };
                            if ok {
                                self.show_toast(
                                    SnackbarKind::Info,
                                    if replace {
                                        format!("Replaced with {}", finished.format.label())
                                    } else {
                                        format!("Rasterized to {}", finished.format.label())
                                    },
                                    cx,
                                );
                            } else {
                                self.show_toast(
                                    SnackbarKind::Error,
                                    "Rasterize failed: output could not be saved",
                                    cx,
                                );
                            }
                        }
                        Err(err) => {
                            self.show_toast(SnackbarKind::Error, err, cx);
                        }
                    }
                }
                Err(TryRecvError::Empty) => index += 1,
                Err(TryRecvError::Disconnected) => {
                    let finished = self.rasterize.jobs.remove(index);
                    changed = true;
                    if finished.generation == current_gen {
                        self.show_toast(SnackbarKind::Error, "Rasterize failed", cx);
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{rasterize_output_name, resolve_rasterize_ids};
    use duckx_core::{
        AddObject, AssetId, Bookmark, ComicGrid, Frame, Group, Image, Line, MakeClippingMask,
        NewObject, OpResult, Payload, Session, Text, Transform2D, Vec2, VectorPath,
    };
    use duckx_render::{RasterFormat, is_rasterizable};

    #[test]
    fn rasterize_output_name_handles_single_and_multiple_names() {
        assert_eq!(
            rasterize_output_name(&["Cat.png"], RasterFormat::WebP),
            "Cat-raster.webp"
        );
        assert_eq!(
            rasterize_output_name(&["Photo-raster.JPG"], RasterFormat::Png),
            "Photo-raster.png"
        );
        assert_eq!(
            rasterize_output_name(&["  "], RasterFormat::Bmp),
            "Object-raster.bmp"
        );
        assert_eq!(
            rasterize_output_name(&["A", "B"], RasterFormat::Jpeg),
            "Rasterized.jpg"
        );
    }

    #[test]
    fn is_rasterizable_accepts_visual_objects_and_rejects_containers() {
        assert!(is_rasterizable(&Payload::Image(Image {
            asset: AssetId::from_digest([0; 32]),
            width: 10.0,
            height: 10.0,
            pip_state: None,
            url: None,
            opacity: 1.0,
        })));
        assert!(is_rasterizable(&Payload::Path(VectorPath::rectangle(
            10.0, 10.0, 0.0
        ))));
        assert!(is_rasterizable(&Payload::Text(Text::new("hi"))));
        let (line, _) = Line::from_endpoints(
            Vec2::ZERO,
            Vec2::new(10.0, 0.0),
            duckx_core::Rgba::BLACK,
            2.0,
        );
        assert!(is_rasterizable(&Payload::Line(line)));
        assert!(is_rasterizable(&Payload::ComicGrid(ComicGrid::new())));
        let mut clip = Group::new(40.0, 40.0);
        clip.clip = true;
        assert!(is_rasterizable(&Payload::Group(clip)));
        assert!(is_rasterizable(&Payload::Group(Group::new(40.0, 40.0))));
        assert!(!is_rasterizable(&Payload::Frame(Frame::new(100.0, 100.0))));
        assert!(!is_rasterizable(&Payload::Bookmark(Bookmark::new(
            "Bookmark",
            duckx_core::Rgba::BLACK,
            duckx_core::Rgba::BLACK,
        ))));
    }

    #[test]
    fn resolve_rasterize_ids_folds_clip_members_when_rasterizing_with_siblings() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(mask) = session.exec(AddObject {
            name: "mask".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 100.0,
                height: 100.0,
                bytes: b"px".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add photo");
        };
        let OpResult::Done(comic) = session.exec(AddObject {
            name: "comic".into(),
            object: NewObject::ComicGrid(ComicGrid::new()),
            transform: Transform2D {
                translation: Vec2::new(200.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add comic");
        };
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };

        // Marquee-style selection: clip members + sibling (and sometimes the group too).
        let resolved = resolve_rasterize_ids(session.document(), [mask, photo, group, comic]);
        assert_eq!(resolved.len(), 2);
        assert!(resolved.contains(&group));
        assert!(resolved.contains(&comic));
        assert!(!resolved.contains(&mask));
        assert!(!resolved.contains(&photo));
        // Back-to-front: comic was created before the clip group.
        assert_eq!(resolved, vec![comic, group]);
    }

    #[test]
    fn resolve_and_replace_regular_group_in_one_undo_step() {
        use duckx_core::{GroupObjects, ReplaceObjectsWithImage};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "a".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "b".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(60.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add b");
        };
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };

        let resolved = resolve_rasterize_ids(session.document(), [group]);
        assert_eq!(resolved, vec![group]);

        let OpResult::Done(replaced) = session.exec(ReplaceObjectsWithImage {
            name: "Group-raster.png".into(),
            width: 100.0,
            height: 40.0,
            bytes: vec![1, 2, 3, 4],
            transform: Transform2D::IDENTITY,
            parent: None,
            remove_ids: resolved,
        }) else {
            panic!("replace group");
        };
        assert!(session.document().object(replaced).is_some());
        assert!(session.document().object(group).is_none());
        assert!(session.document().object(a).is_none());
        assert!(session.document().object(b).is_none());

        assert!(session.undo());
        assert!(session.document().object(group).is_some());
        assert!(session.document().object(a).is_some());
        assert!(session.document().object(b).is_some());
    }
}
