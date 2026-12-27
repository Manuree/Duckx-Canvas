//! Drag-and-drop file placement and background async image import.

use super::*;

impl Editor {
    pub(super) fn place_files_at(
        &mut self,
        world: Vec2,
        paths: &[PathBuf],
        from_drop: bool,
        keep_tool: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        const MAX_DOC_BYTES: u64 = 512 * 1024;
        let mut image_paths = Vec::new();
        let mut svg_items: Vec<(String, f32, f32, Vec<u8>)> = Vec::new();
        let mut doc_items: Vec<(bool, String, String, String)> = Vec::new();
        let mut skipped = 0usize;

        for path in paths {
            if !path.is_file() {
                skipped += 1;
                continue;
            }
            if is_image_path(path) {
                image_paths.push(path.clone());
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "svg" {
                let Ok(meta) = std::fs::metadata(path) else {
                    skipped += 1;
                    continue;
                };
                if meta.len() == 0 || meta.len() > duckx_render::MAX_SVG_BYTES as u64 {
                    skipped += 1;
                    continue;
                }
                let Ok(bytes) = std::fs::read(path) else {
                    skipped += 1;
                    continue;
                };
                let Some((iw, ih)) = duckx_render::svg_intrinsic_size(&bytes) else {
                    skipped += 1;
                    continue;
                };
                let (w, h) = fit_edge(iw.max(48.0), ih.max(48.0), IMAGE_MAX);
                let name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("SVG")
                    .to_string();
                svg_items.push((name, w, h, bytes));
                continue;
            }
            let Ok(meta) = std::fs::metadata(path) else {
                skipped += 1;
                continue;
            };
            if meta.len() == 0 || meta.len() > MAX_DOC_BYTES {
                skipped += 1;
                continue;
            }
            let Ok(content) = std::fs::read_to_string(path) else {
                skipped += 1;
                continue;
            };
            if content.trim().is_empty() {
                skipped += 1;
                continue;
            }
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file.txt")
                .to_string();
            if matches!(ext.as_str(), "md" | "markdown") {
                doc_items.push((true, filename, String::new(), content));
            } else if duckx_core::is_supported_code_path(path) {
                let lang = duckx_core::code_language_from_filename(&filename)
                    .unwrap_or("plain")
                    .to_string();
                doc_items.push((false, filename, lang, content));
            } else if let Some(importer) = self.matching_plugin_importer(path) {
                self.start_plugin_import(path.clone(), importer, None, cx);
                continue;
            } else {
                skipped += 1;
            }
        }

        let comic_consumed_images = from_drop
            && !image_paths.is_empty()
            && self.try_drop_images_on_comic_grid(world, &image_paths, cx);

        let mut doc_start_x = world.x;
        let mut doc_start_y = world.y;
        let parent = self.session.isolated_group();
        let mut batch_items: Vec<AddObject> = Vec::with_capacity(doc_items.len() + svg_items.len());
        let mut cur_y = doc_start_y;
        for (name, w, h, bytes) in svg_items {
            batch_items.push(AddObject {
                name,
                object: NewObject::Svg {
                    width: w,
                    height: h,
                    color: DEFAULT_STROKE,
                    preserve_colors: true,
                    bytes,
                },
                transform: Transform2D {
                    translation: Vec2::new(doc_start_x - w * 0.5, cur_y - h * 0.5),
                    ..Transform2D::IDENTITY
                },
                parent,
            });
            cur_y += h + 24.0;
        }
        for (is_md, filename, lang, content) in doc_items {
            if is_md {
                let md = Markdown::new(content, &filename);
                let h = md.height;
                let name = md.filename.to_string();
                batch_items.push(AddObject {
                    name,
                    object: NewObject::Markdown(md),
                    transform: Transform2D {
                        translation: Vec2::new(doc_start_x, cur_y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                });
                cur_y += h + 24.0;
            } else {
                let code = CodeBlock::new(content, &lang, &filename);
                let h = code.height;
                let name = code.filename.to_string();
                batch_items.push(AddObject {
                    name,
                    object: NewObject::CodeBlock(code),
                    transform: Transform2D {
                        translation: Vec2::new(doc_start_x, cur_y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                });
                cur_y += h + 24.0;
            }
        }
        let _ = (&mut doc_start_x, &mut doc_start_y);

        let mut placed_count = 0usize;
        if !batch_items.is_empty()
            && let OpResult::Done(ids) = self.session.exec(AddObjectsBatch { items: batch_items })
        {
            placed_count = ids.len();
            self.bento.popover_open = false;
            self.bento.session = None;
            self.finish_creation_tool(keep_tool);
        }

        if let Some(window) = window {
            self.focus.focus(window, cx);
        }

        if !comic_consumed_images && !image_paths.is_empty() {
            self.start_async_image_import(
                world,
                image_paths,
                from_drop,
                keep_tool,
                skipped,
                placed_count,
                cx,
            );
            return true;
        }

        if placed_count > 0 {
            self.doc_io.status = if skipped > 0 {
                Some(format!(
                    "Skipped {skipped} unsupported or oversized file(s)"
                ))
            } else {
                None
            };
            let verb = if from_drop { "Dropped" } else { "Pasted" };
            let msg = if skipped > 0 {
                format!("{verb} {placed_count} file(s) ({skipped} skipped)")
            } else {
                format!("{verb} {placed_count} file(s)")
            };
            self.show_toast(SnackbarKind::Info, msg, cx);
            cx.notify();
            true
        } else if comic_consumed_images {
            true
        } else {
            if skipped > 0 {
                self.show_toast(
                    SnackbarKind::Warning,
                    "Files must be images, Markdown, or UTF-8 source files under 512 KB",
                    cx,
                );
            }
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_async_image_import(
        &mut self,
        world: Vec2,
        image_paths: Vec<PathBuf>,
        from_drop: bool,
        keep_tool: bool,
        initial_skipped: usize,
        doc_placed_count: usize,
        cx: &mut Context<Self>,
    ) {
        let total = image_paths.len();
        let target_parent = self.session.isolated_group();
        let (task_id, cancel_flag) = self.tasks.start(
            TaskKind::ImageImport,
            format!("Importing {total} image(s)"),
            Some(format!("0 / {total}")),
            Some(0.0),
            true,
        );
        self.request_task_pump(cx);

        enum ImportMsg {
            Loaded {
                index: usize,
                done: usize,
                label: String,
                data: Option<(String, Vec<u8>, f32, f32)>,
            },
            Done {
                cancelled: bool,
            },
        }

        let (tx, rx) = mpsc::channel::<ImportMsg>();
        std::thread::Builder::new()
            .name("duckx-image-import".to_string())
            .spawn(move || {
                let worker_count = total.clamp(1, 4);
                let cursor = std::sync::Mutex::new(image_paths.into_iter().enumerate());
                let done_counter = std::sync::atomic::AtomicUsize::new(0);
                std::thread::scope(|scope| {
                    for _ in 0..worker_count {
                        scope.spawn(|| {
                            loop {
                                if cancel_flag.load(Ordering::Relaxed) {
                                    break;
                                }
                                let next = {
                                    let Ok(mut guard) = cursor.lock() else {
                                        break;
                                    };
                                    guard.next()
                                };
                                let Some((index, path)) = next else {
                                    break;
                                };
                                if cancel_flag.load(Ordering::Relaxed) {
                                    break;
                                }
                                let label = image_label(&path);
                                let data = read_image(&path).map(|(bytes, width, height)| {
                                    (label.clone(), bytes, width, height)
                                });
                                let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                                if tx
                                    .send(ImportMsg::Loaded {
                                        index,
                                        done,
                                        label,
                                        data,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        });
                    }
                });
                let _ = tx.send(ImportMsg::Done {
                    cancelled: cancel_flag.load(Ordering::Relaxed),
                });
            })
            .ok();

        cx.spawn(async move |this, cx| {
            let mut results: Vec<(usize, String, Vec<u8>, f32, f32)> = Vec::with_capacity(total);
            let mut skipped_images = 0usize;
            loop {
                let mut drained = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(msg) => drained.push(msg),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            drained.push(ImportMsg::Done { cancelled: false });
                            break;
                        }
                    }
                }

                if drained.is_empty() {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    continue;
                }

                let mut finished_cancelled: Option<bool> = None;
                let mut latest_progress: Option<(usize, String)> = None;
                for msg in drained {
                    match msg {
                        ImportMsg::Loaded {
                            index,
                            done,
                            label,
                            data,
                        } => {
                            latest_progress = Some((done, label));
                            if let Some((name, bytes, w, h)) = data {
                                results.push((index, name, bytes, w, h));
                            } else {
                                skipped_images += 1;
                            }
                        }
                        ImportMsg::Done { cancelled } => {
                            finished_cancelled = Some(cancelled);
                        }
                    }
                }

                if let Some((done, label)) = latest_progress {
                    let _ = this.update(cx, |this, cx| {
                        this.tasks.update_progress(
                            task_id,
                            Some((done as f32 / total.max(1) as f32).clamp(0.0, 1.0)),
                            Some(format!("{done} / {total} · {label}")),
                        );
                        cx.notify();
                    });
                }

                if let Some(was_cancelled) = finished_cancelled {
                    results.sort_by_key(|(idx, ..)| *idx);
                    let loaded_images: Vec<(String, Vec<u8>, f32, f32)> = results
                        .into_iter()
                        .map(|(_, name, bytes, w, h)| (name, bytes, w, h))
                        .collect();
                    let _ = this.update(cx, |this, cx| {
                        this.finish_async_image_import(
                            task_id,
                            world,
                            target_parent,
                            loaded_images,
                            from_drop,
                            keep_tool,
                            initial_skipped + skipped_images,
                            doc_placed_count,
                            was_cancelled,
                            total,
                            cx,
                        );
                    });
                    break;
                }
            }
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_async_image_import(
        &mut self,
        task_id: TaskId,
        world: Vec2,
        target_parent: Option<ObjectId>,
        loaded_images: Vec<(String, Vec<u8>, f32, f32)>,
        from_drop: bool,
        keep_tool: bool,
        skipped: usize,
        doc_placed_count: usize,
        was_cancelled: bool,
        requested_total: usize,
        cx: &mut Context<Self>,
    ) {
        if loaded_images.is_empty() {
            if was_cancelled {
                self.tasks
                    .mark_cancelled(task_id, Some("Import stopped".to_string()));
                self.show_toast(SnackbarKind::Warning, "Image import cancelled", cx);
            } else {
                self.tasks.fail(task_id, "No readable image files");
                if doc_placed_count == 0 {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "Files must be images, Markdown, or UTF-8 source files under 512 KB",
                        cx,
                    );
                }
            }
            cx.notify();
            return;
        }

        let parent = target_parent.filter(|&p| self.session.document().object(p).is_some());
        let mut batch_items: Vec<AddObject> = Vec::with_capacity(loaded_images.len());
        if loaded_images.len() == 1 {
            let (name, bytes, raw_w, raw_h) = loaded_images.into_iter().next().unwrap();
            let (w, h) = fit_edge(raw_w, raw_h, IMAGE_MAX);
            let origin = Vec2::new(world.x - w * 0.5, world.y - h * 0.5);
            let object = if duckx_core::is_animated_image_bytes(&bytes) {
                NewObject::AnimatedImage {
                    width: w,
                    height: h,
                    bytes,
                }
            } else {
                NewObject::Image {
                    width: w,
                    height: h,
                    bytes,
                }
            };
            batch_items.push(AddObject {
                name,
                object,
                transform: Transform2D {
                    translation: origin,
                    ..Transform2D::IDENTITY
                },
                parent,
            });
        } else {
            let fitted: Vec<(f32, f32)> = loaded_images
                .iter()
                .map(|(_, _, raw_w, raw_h)| fit_edge(*raw_w, *raw_h, IMAGE_CELL))
                .collect();
            let bento_items: Vec<BentoItem> = fitted
                .iter()
                .enumerate()
                .map(|(i, &(w, h))| {
                    let w = w.max(1.0);
                    let h = h.max(1.0);
                    BentoItem {
                        id: ObjectId::from_parts((i + 1) as u32, 1)
                            .expect("non-zero bento placeholder id"),
                        aspect: w / h,
                        area: w * h,
                    }
                })
                .collect();
            let placements =
                compute_bento_layout_with(&bento_items, self.themes.bento_gap, self.bento.pattern);
            let mut max_x = 0.0_f32;
            let mut max_y = 0.0_f32;
            for p in &placements {
                max_x = max_x.max(p.origin.x + p.size.x);
                max_y = max_y.max(p.origin.y + p.size.y);
            }
            let collage_origin = Vec2::new(world.x - max_x * 0.5, world.y - max_y * 0.5);
            for ((name, bytes, _, _), placement) in loaded_images.into_iter().zip(placements) {
                let object = if duckx_core::is_animated_image_bytes(&bytes) {
                    NewObject::AnimatedImage {
                        width: placement.size.x,
                        height: placement.size.y,
                        bytes,
                    }
                } else {
                    NewObject::Image {
                        width: placement.size.x,
                        height: placement.size.y,
                        bytes,
                    }
                };
                batch_items.push(AddObject {
                    name,
                    object,
                    transform: Transform2D {
                        translation: Vec2::new(
                            collage_origin.x + placement.origin.x,
                            collage_origin.y + placement.origin.y,
                        ),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                });
            }
        }

        let mut img_placed = 0usize;
        if !batch_items.is_empty()
            && let OpResult::Done(ids) = self.session.exec(AddObjectsBatch { items: batch_items })
        {
            img_placed = ids.len();
            for id in ids {
                if let Some(Payload::Image(img)) = self.session.document().object_payload(id) {
                    self.task_ui.pending_import_objects.insert(id, img.asset);
                }
            }
            self.bento.popover_open = false;
            self.bento.session = None;
            self.finish_creation_tool(keep_tool);
        }

        if was_cancelled {
            self.tasks.mark_cancelled(
                task_id,
                Some(format!("Imported {img_placed} / {requested_total}")),
            );
        } else {
            self.tasks
                .complete(task_id, Some(format!("{img_placed} image(s)")));
        }

        let total_placed = doc_placed_count + img_placed;
        if total_placed > 0 {
            self.doc_io.status = if skipped > 0 {
                Some(format!(
                    "Skipped {skipped} unsupported or oversized file(s)"
                ))
            } else {
                None
            };
            let verb = if from_drop { "Dropped" } else { "Pasted" };
            let msg = if skipped > 0 {
                format!("{verb} {total_placed} file(s) ({skipped} skipped)")
            } else {
                format!("{verb} {total_placed} file(s)")
            };
            self.show_toast(SnackbarKind::Info, msg, cx);
        }
        self.request_task_pump(cx);
        cx.notify();
    }
}
