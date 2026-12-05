//! Context-menu Rasterize tool: composites selected images, vectors, text, and
//! comic grids into a new bitmap image object on a background thread.

use std::sync::OnceLock;
use std::thread;

use duckx_render::{
    ComicRasterSource, RasterFormat, RasterItem, RasterItemKind, RasterOutput, RasterTextFont,
    rasterize_items,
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

/// Returns `true` when `payload` can be rendered into a bitmap by the Rasterize tool.
pub(super) fn is_rasterizable(payload: &Payload) -> bool {
    matches!(
        payload,
        Payload::Image(_)
            | Payload::Path(_)
            | Payload::Svg(_)
            | Payload::Text(_)
            | Payload::Line(_)
            | Payload::Draw(_)
            | Payload::ComicGrid(_)
    )
}

/// Builds the output object name for a rasterized selection.
pub(super) fn rasterize_output_name(names: &[&str], format: RasterFormat) -> String {
    let ext = format.extension();
    if names.len() != 1 {
        return format!("Rasterized.{ext}");
    }
    let trimmed = names[0].trim();
    let mut base = if trimmed.is_empty() { "Object" } else { trimmed };
    for known_ext in [".png", ".jpg", ".jpeg", ".webp", ".bmp"] {
        if let Some(stem) = strip_suffix_ignore_ascii_case(base, known_ext) {
            base = stem;
            break;
        }
    }
    base = base.strip_suffix("-raster").unwrap_or(base).trim();
    if base.is_empty() {
        base = "Object";
    }
    format!("{base}-raster.{ext}")
}

fn strip_suffix_ignore_ascii_case<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    if value.len() < suffix.len() {
        return None;
    }
    let split = value.len() - suffix.len();
    if value.is_char_boundary(split) && value[split..].eq_ignore_ascii_case(suffix) {
        Some(&value[..split])
    } else {
        None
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

pub(super) fn collect_bundled_fonts(cx: &App) -> &'static [RasterTextFont] {
    static BUNDLED_FONTS: OnceLock<Vec<RasterTextFont>> = OnceLock::new();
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
    pub(super) fn selected_rasterizable_ids(&self) -> Vec<ObjectId> {
        let document = self.session.document();
        let mut entries: Vec<(i32, u32, u32, ObjectId)> = self
            .session
            .selection()
            .iter()
            .filter_map(|id| {
                let object = document.object(id)?;
                let payload = document.object_payload(id)?;
                is_rasterizable(&payload).then_some((
                    object.z_index(),
                    id.index(),
                    id.generation(),
                    id,
                ))
            })
            .collect();
        entries.sort_by_key(|&(z, idx, generation, _)| (z, idx, generation));
        entries.into_iter().map(|(_, _, _, id)| id).collect()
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
        let ids = self.selected_rasterizable_ids();
        if ids.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "Select an image, shape, text, vector, or comic grid to rasterize",
                cx,
            );
            return;
        }

        let fallback_fill = self.fallback_path_fill();
        let mut items = Vec::with_capacity(ids.len());
        let mut names = Vec::with_capacity(ids.len());
        let mut common_parent: Option<Option<ObjectId>> = None;
        let mut has_text = false;

        let document = self.session.document();
        for id in &ids {
            let Some(object) = document.object(*id) else {
                continue;
            };
            let Some(payload) = document.object_payload(*id) else {
                continue;
            };
            let kind = match payload {
                Payload::Image(image) => {
                    let Some(bytes) = document.asset_bytes(image.asset) else {
                        self.show_toast(
                            SnackbarKind::Error,
                            "Rasterize failed: image data missing",
                            cx,
                        );
                        return;
                    };
                    RasterItemKind::Image {
                        width: image.width,
                        height: image.height,
                        bytes,
                        decoded: self.images.decoded(image.asset).cloned(),
                    }
                }
                Payload::Path(path) => RasterItemKind::Path {
                    path,
                    fallback_fill,
                },
                Payload::Svg(svg) => {
                    let Some(bytes) = document.asset_bytes(svg.asset) else {
                        self.show_toast(
                            SnackbarKind::Error,
                            "Rasterize failed: SVG data missing",
                            cx,
                        );
                        return;
                    };
                    RasterItemKind::Svg {
                        width: svg.width,
                        height: svg.height,
                        bytes,
                        color: svg.color,
                        preserve_colors: svg.preserve_colors,
                    }
                }
                Payload::Text(text) => {
                    has_text = true;
                    RasterItemKind::Text {
                        text,
                        default_font_family: UI_FONT_FAMILY.to_string(),
                    }
                }
                Payload::Line(line) => RasterItemKind::Line(line),
                Payload::Draw(draw) => RasterItemKind::Draw(draw),
                Payload::ComicGrid(grid) => {
                    let mut sources = HashMap::new();
                    let mut missing = false;
                    grid.for_each_asset(&mut |asset| {
                        if sources.contains_key(&asset) {
                            return;
                        }
                        let Some(bytes) = document.asset_bytes(asset) else {
                            missing = true;
                            return;
                        };
                        sources.insert(
                            asset,
                            ComicRasterSource {
                                bytes,
                                decoded: self.images.decoded(asset).cloned(),
                            },
                        );
                    });
                    if missing {
                        self.show_toast(
                            SnackbarKind::Error,
                            "Rasterize failed: comic panel image data missing",
                            cx,
                        );
                        return;
                    }
                    RasterItemKind::ComicGrid { grid, sources }
                }
                _ => continue,
            };

            let parent = object.parent();
            common_parent = Some(match common_parent {
                None => parent,
                Some(prev) if prev == parent => prev,
                Some(_) => None,
            });
            names.push(object.name());
            items.push(RasterItem {
                transform: object.transform(),
                kind,
            });
        }

        if items.is_empty() {
            return;
        }

        let name = rasterize_output_name(&names, format);
        let parent = common_parent.flatten();
        let extra_fonts: &[RasterTextFont] = if has_text {
            collect_bundled_fonts(cx)
        } else {
            &[]
        };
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
                            let transform = Transform2D {
                                translation: Vec2::new(
                                    output.world_bounds.max.x + RASTERIZE_OUTPUT_GAP,
                                    output.world_bounds.min.y,
                                ),
                                rotation: 0.0,
                                scale: Vec2::new(1.0, 1.0),
                            };
                            match self.session.exec(AddObject {
                                name: finished.name,
                                object: NewObject::Image {
                                    width,
                                    height,
                                    bytes: output.encoded_bytes,
                                },
                                transform,
                                parent: finished.parent,
                            }) {
                                OpResult::Done(_) => {
                                    self.show_toast(
                                        SnackbarKind::Info,
                                        format!("Rasterized to {}", finished.format.label()),
                                        cx,
                                    );
                                }
                                OpResult::Rejected(_) => {
                                    self.show_toast(
                                        SnackbarKind::Error,
                                        "Rasterize failed: output could not be saved",
                                        cx,
                                    );
                                }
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
    use super::{is_rasterizable, rasterize_output_name};
    use duckx_core::{
        AssetId, Bookmark, ComicGrid, Frame, Image, Line, Payload, Text, Vec2, VectorPath,
    };
    use duckx_render::RasterFormat;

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
        assert!(!is_rasterizable(&Payload::Frame(Frame::new(100.0, 100.0))));
        assert!(!is_rasterizable(&Payload::Bookmark(Bookmark::new(
            "Bookmark",
            duckx_core::Rgba::BLACK,
            duckx_core::Rgba::BLACK,
        ))));
    }
}
