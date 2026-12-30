//! Image-to-ASCII Converter modal and UI Stamps / BIG Banner modal for `AsciiArtboard`.

use std::sync::Arc;

use duckx_core::DocumentTheme;
use gpui::prelude::FluentBuilder;
use gpui_duckx::{Column, Row, SegmentedControl, SegmentedOption, Slider, Switch, TextInput};

use super::*;

impl Editor {
    pub(crate) fn open_ascii_image_modal_for_board(
        &mut self,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        self.ascii.close_popovers();
        let options = AsciiImageOptions {
            width: ascii.grid_width.clamp(16, 160),
            cell_aspect: (ascii.cell_width / ascii.cell_height.max(1.0)).clamp(0.2, 2.0),
            invert: matches!(ascii.theme, DocumentTheme::Dark),
            resize_board: true,
            ..AsciiImageOptions::default()
        };
        self.ascii.image_modal = Some(AsciiImageModalState {
            target: AsciiImageTarget::ExistingBoard(id),
            source_label: "No image loaded".to_string(),
            decoded: None,
            resized_cache: None,
            options,
            preview_grid: None,
            error: None,
            geometry: None,
            preview_scroll: ScrollHandle::new(),
            controls_scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(crate) fn open_ascii_image_modal_for_image(
        &mut self,
        img_id: ObjectId,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Image(img)) = self.session.document().object_payload(img_id) else {
            return;
        };
        let label = self
            .session
            .document()
            .object(img_id)
            .map(|o| o.name().to_string())
            .unwrap_or_else(|| "Image".to_string());
        let (decoded, error) = match self.session.document().asset_bytes(img.asset) {
            Some(bytes) => match duckx_core::decode_image_to_rgba(&bytes) {
                Ok(rgba) => (Some(Arc::new(duckx_core::prepare_ascii_proxy_image(&rgba))), None),
                Err(err) => (None, Some(err)),
            },
            None => (None, Some("Image bytes not found in document.".to_string())),
        };
        self.ascii.close_popovers();
        let options = AsciiImageOptions {
            width: 64,
            invert: false,
            resize_board: true,
            ..AsciiImageOptions::default()
        };
        let mut resized_cache = None;
        let preview_grid = decoded.as_deref().map(|rgba| {
            let (w, h, cells) =
                duckx_core::rgba_image_to_ascii_grid_cached(rgba, &options, &mut resized_cache);
            (w, h, Arc::new(cells))
        });
        self.ascii.image_modal = Some(AsciiImageModalState {
            target: AsciiImageTarget::NewFromImageObject(img_id),
            source_label: label,
            decoded,
            resized_cache,
            options,
            preview_grid,
            error,
            geometry: None,
            preview_scroll: ScrollHandle::new(),
            controls_scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(crate) fn recompute_ascii_image_preview(&mut self) {
        let Some(modal) = self.ascii.image_modal.as_mut() else {
            return;
        };
        modal.preview_grid = modal.decoded.as_deref().map(|rgba| {
            let (w, h, cells) = duckx_core::rgba_image_to_ascii_grid_cached(
                rgba,
                &modal.options,
                &mut modal.resized_cache,
            );
            (w, h, Arc::new(cells))
        });
    }

    fn pick_ascii_source_image_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Image for ASCII Conversion".into()),
        });
        cx.spawn(async move |this, cx| {
            let paths = match picker_outcome(rx.await) {
                PickerOutcome::Picked(paths) => paths,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(err) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(modal) = this.ascii.image_modal.as_mut() {
                            modal.error = Some(err);
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let label = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("image")
                .to_string();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&path)
                        .map_err(|e| format!("Failed to read file: {e}"))?;
                    let rgba = duckx_core::decode_image_to_rgba(&bytes)?;
                    Ok::<_, String>(duckx_core::prepare_ascii_proxy_image(&rgba))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(modal) = this.ascii.image_modal.as_mut() else {
                    return;
                };
                match result {
                    Ok(rgba) => {
                        modal.source_label = label;
                        modal.decoded = Some(Arc::new(rgba));
                        modal.resized_cache = None;
                        modal.error = None;
                        this.recompute_ascii_image_preview();
                    }
                    Err(err) => {
                        modal.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn paste_ascii_source_image_clipboard(&mut self, cx: &mut Context<Self>) {
        let action = clipboard::read_clipboard_action(cx);
        let Some(modal) = self.ascii.image_modal.as_mut() else {
            return;
        };
        match action {
            ClipboardPasteAction::ExternalImage { bytes, .. } => {
                match duckx_core::decode_image_to_rgba(&bytes) {
                    Ok(rgba) => {
                        modal.source_label = "Clipboard image".to_string();
                        modal.decoded = Some(Arc::new(duckx_core::prepare_ascii_proxy_image(&rgba)));
                        modal.resized_cache = None;
                        modal.error = None;
                        self.recompute_ascii_image_preview();
                    }
                    Err(err) => modal.error = Some(err),
                }
            }
            ClipboardPasteAction::ExternalFiles(paths) => {
                if let Some(path) = paths.into_iter().find(|p| is_image_path(p)) {
                    let label = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("image")
                        .to_string();
                    match std::fs::read(&path)
                        .map_err(|e| format!("Failed to read file: {e}"))
                        .and_then(|b| duckx_core::decode_image_to_rgba(&b))
                    {
                        Ok(rgba) => {
                            modal.source_label = label;
                            modal.decoded =
                                Some(Arc::new(duckx_core::prepare_ascii_proxy_image(&rgba)));
                            modal.resized_cache = None;
                            modal.error = None;
                            self.recompute_ascii_image_preview();
                        }
                        Err(err) => modal.error = Some(err),
                    }
                } else {
                    modal.error = Some("No image found in clipboard.".to_string());
                }
            }
            _ => {
                modal.error = Some("Clipboard does not contain an image.".to_string());
            }
        }
        cx.notify();
    }

    fn apply_ascii_image_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.ascii.image_modal.take() else {
            return;
        };
        let Some((w, h, cells)) = modal.preview_grid else {
            return;
        };
        match modal.target {
            AsciiImageTarget::ExistingBoard(id) => {
                let Some(Payload::AsciiArtboard(mut ascii)) =
                    self.session.document().object_payload(id)
                else {
                    return;
                };
                if modal.options.resize_board {
                    ascii.resize_grid(w, h);
                }
                let content: String = cells.iter().copied().collect();
                let layer_id = ascii.add_layer(
                    format!("Image · {}", modal.source_label),
                    AsciiLayerKind::Image {
                        x: 0,
                        y: 0,
                        width: w,
                        height: h,
                        source_label: modal.source_label,
                        content,
                        transparent_spaces: false,
                    },
                );
                let _ = self.session.exec(SetAsciiArtboard {
                    id,
                    ascii,
                    coalesce: false,
                });
                self.ascii.selection = None;
                self.ascii.select_single_layer(id, layer_id);
                self.show_toast(SnackbarKind::Info, "Added image layer to Ascii Artboard", cx);
            }
            AsciiImageTarget::NewFromImageObject(img_id) => {
                let mut board = AsciiArtboard::new();
                apply_ascii_grid_to_board(&mut board, w, h, cells.as_ref().clone(), true);
                let title = format!("{} (ASCII)", modal.source_label);
                board.set_title(&title);
                let pos = self
                    .session
                    .document()
                    .world_aabb(img_id)
                    .map(|b| Vec2::new(b.max.x + 24.0, b.min.y))
                    .unwrap_or(Vec2::ZERO);
                if let OpResult::Done(new_id) = self.session.exec(AddObject {
                    name: title,
                    object: NewObject::AsciiArtboard(board),
                    transform: Transform2D {
                        translation: pos,
                        ..Transform2D::IDENTITY
                    },
                    parent: self.session.isolated_group(),
                }) {
                    self.session.select_only(new_id);
                    self.show_toast(SnackbarKind::Info, "Created Ascii Artboard from image", cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn ascii_image_modal_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.ascii.image_modal.as_ref()?;
        let view = cx.entity();
        let is_existing = matches!(modal.target, AsciiImageTarget::ExistingBoard(_));
        let opts = &modal.options;
        let has_preview = modal.preview_grid.is_some();
        let dims_text = modal
            .preview_grid
            .as_ref()
            .map(|(w, h, _)| format!("{w} × {h}"))
            .unwrap_or_else(|| "—".to_string());
        let footer_summary = modal
            .preview_grid
            .as_ref()
            .map(|(w, h, _)| format!("{w} × {h} chars · {}", opts.charset.label()))
            .unwrap_or_else(|| "No image loaded".to_string());

        let geometry = modal.geometry.unwrap_or_else(|| {
            ModalGeometry::centered(
                viewport,
                size(px(820.0), px(600.0)),
                size(px(640.0), px(440.0)),
            )
        });

        let accent_border = to_hsla(theme.accent);
        let accent_bg = to_hsla(theme.accent.opacity(0.14));
        let field_bg = to_hsla(theme.field.bg);
        let field_border = to_hsla(theme.border);
        let hover_bg = to_hsla(theme.field.hover_bg);
        let text_primary = to_hsla(theme.text.primary);
        let text_muted = to_hsla(theme.text.muted);
        let small_radius = px(theme.frame.radius(FrameTier::Small));
        let med_radius = px(theme.frame.radius(FrameTier::Medium));

        // ── Left Column: Header info strip + auto-fitted live ASCII preview well ──
        let mut preview_header = Row::new()
            .fill()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density)
            .child(
                Icon::new("photo")
                    .size(px(14.0))
                    .color(theme.text.muted)
                    .theme(theme.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        UiText::new(modal.source_label.clone())
                            .xs()
                            .muted()
                            .truncate()
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        if has_preview {
            preview_header = preview_header.child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(small_radius)
                    .bg(field_bg)
                    .border_1()
                    .border_color(field_border)
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(11.0))
                    .text_color(text_muted)
                    .child(dims_text),
            );
        }

        let preview_content = if let Some(err) = &modal.error {
            div()
                .min_w_full()
                .min_h_full()
                .p(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(
                    Icon::new("alert-circle")
                        .size(px(28.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
                .child(
                    UiText::new(err.clone())
                        .sm()
                        .muted()
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element()
        } else if let Some((pw, ph, cells)) = &modal.preview_grid {
            let pw = *pw;
            let ph = *ph;
            let cells = Arc::clone(cells);
            let avail_w = (f32::from(geometry.size.width) - 340.0).max(200.0);
            let avail_h = (f32::from(geometry.size.height) - 180.0).max(160.0);
            let font_px = (avail_w / (pw as f32 * 0.62).max(1.0))
                .min(avail_h / (ph as f32 * 1.12).max(1.0))
                .clamp(4.0, 14.0);
            let cell_w = px(font_px * 0.62);
            let cell_h = px(font_px * 1.12);
            let font_size = px(font_px);
            div()
                .min_w_full()
                .min_h_full()
                .p(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    gpui::canvas(
                        |_bounds, _window, _cx| {},
                        move |bounds, _prepaint, window, cx| {
                            let font = gpui::Font {
                                family: SharedString::from(MONO_FONT_FAMILY),
                                weight: FontWeight::NORMAL,
                                style: gpui::FontStyle::Normal,
                                features: gpui::FontFeatures::default(),
                                fallbacks: None,
                            };
                            let mut shaped_cache: std::collections::HashMap<char, gpui::ShapedLine> =
                                std::collections::HashMap::new();
                            for y in 0..ph {
                                let row_off = y * pw;
                                let py = bounds.origin.y + cell_h * y as f32;
                                for x in 0..pw {
                                    let ch = cells.get(row_off + x).copied().unwrap_or(' ');
                                    if ch == ' ' {
                                        continue;
                                    }
                                    let shaped = shaped_cache.entry(ch).or_insert_with(|| {
                                        let s = SharedString::from(ch.to_string());
                                        let run = gpui::TextRun {
                                            len: s.len(),
                                            font: font.clone(),
                                            color: text_primary,
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        };
                                        window.text_system().shape_line(s, font_size, &[run], None)
                                    });
                                    let pos = point(bounds.origin.x + cell_w * x as f32, py);
                                    let _ = shaped.paint(
                                        pos,
                                        cell_h,
                                        gpui::TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }
                        },
                    )
                    .w(cell_w * pw as f32)
                    .h(cell_h * ph as f32)
                    .flex_shrink_0(),
                )
                .into_any_element()
        } else {
            div()
                .min_w_full()
                .min_h_full()
                .p(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(
                    Icon::new("photo-spark")
                        .size(px(32.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
                .child(
                    UiText::new("No image loaded")
                        .sm()
                        .semibold()
                        .primary()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    UiText::new("Open an image file or paste from clipboard to preview.")
                        .xs()
                        .muted()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    div()
                        .pt(px(4.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            Button::new("Open File…")
                                .id("ascii-img-empty-open")
                                .icon("photo")
                                .small()
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.pick_ascii_source_image_file(cx);
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Button::new("Paste Image")
                                .id("ascii-img-empty-paste")
                                .icon("clipboard")
                                .small()
                                .ghost()
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.paste_ascii_source_image_clipboard(cx);
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .into_any_element()
        };

        let left_col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(preview_header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .rounded(med_radius)
                    .bg(field_bg)
                    .border_1()
                    .border_color(field_border)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("ascii-img-preview-scroll")
                            .size_full()
                            .overflow_scroll()
                            .track_scroll(&modal.preview_scroll)
                            .on_scroll(|_, window, cx| {
                                cx.stop_propagation();
                                window.refresh();
                            })
                            .child(preview_content),
                    ),
            );

        // ── Right Column: Structured inspector sidebar ──
        let source_row = div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .child(
                div().flex_1().min_w_0().child(
                    Button::new("Open File")
                        .id("ascii-img-open-file")
                        .icon("photo")
                        .small()
                        .fill()
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.pick_ascii_source_image_file(cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Button::new("Paste")
                        .id("ascii-img-paste")
                        .icon("clipboard")
                        .small()
                        .ghost()
                        .fill()
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.paste_ascii_source_image_clipboard(cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            );

        let mut charset_grid = div().w_full().flex().flex_col().gap(px(4.0));
        for row_kinds in AsciiCharsetKind::ALL.chunks(3) {
            let mut row_el = div().w_full().flex().flex_row().gap(px(4.0));
            for &kind in row_kinds {
                let selected = opts.charset == kind;
                let view = view.clone();
                row_el = row_el.child(
                    div()
                        .id(SharedString::from(format!("ascii-charset-{}", kind.as_str())))
                        .flex_1()
                        .min_w_0()
                        .h(px(28.0))
                        .rounded(small_radius)
                        .bg(if selected { accent_bg } else { field_bg })
                        .border_1()
                        .border_color(if selected { accent_border } else { field_border })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| if selected { s } else { s.bg(hover_bg) })
                        .text_size(px(12.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if selected { accent_border } else { text_primary })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                if let Some(m) = this.ascii.image_modal.as_mut() {
                                    m.options.charset = kind;
                                    this.recompute_ascii_image_preview();
                                    cx.notify();
                                }
                            });
                        })
                        .child(kind.label()),
                );
            }
            charset_grid = charset_grid.child(row_el);
        }

        let mut charset_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                UiText::new("Character Set")
                    .xs()
                    .muted()
                    .theme(theme.clone())
                    .density(density),
            )
            .child(charset_grid);

        if opts.charset == AsciiCharsetKind::Custom {
            charset_section = charset_section.child(
                TextInput::new("ascii-custom-ramp", opts.custom_chars.clone())
                    .placeholder("Light → dark (e.g. .:-=+*#@)")
                    .compact()
                    .on_change({
                        let view = view.clone();
                        move |val, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(m) = this.ascii.image_modal.as_mut() {
                                    m.options.custom_chars = val;
                                    this.recompute_ascii_image_preview();
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let adjustments_modified = opts.brightness.abs() > 0.005
            || opts.contrast.abs() > 0.005
            || (opts.threshold - 0.5).abs() > 0.005;
        let mut adj_header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                UiText::new("Adjustments")
                    .xs()
                    .muted()
                    .theme(theme.clone())
                    .density(density),
            );
        if adjustments_modified {
            adj_header = adj_header.child(
                Button::new("Reset")
                    .id("ascii-img-reset-adj")
                    .icon("refresh")
                    .small()
                    .ghost()
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(m) = this.ascii.image_modal.as_mut() {
                                    m.options.brightness = 0.0;
                                    m.options.contrast = 0.0;
                                    m.options.threshold = 0.5;
                                    this.recompute_ascii_image_preview();
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let mut adj_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(adj_header)
            .child(
                Slider::new("ascii-img-cols", opts.width as f32, 12.0..=180.0)
                    .label("Width")
                    .unit(" cols")
                    .precision(0)
                    .on_change({
                        let view = view.clone();
                        move |val, _, cx| {
                            let next = val.round().clamp(12.0, 180.0) as usize;
                            view.update(cx, |this, cx| {
                                if let Some(m) = this.ascii.image_modal.as_mut() {
                                    if m.options.width == next {
                                        return;
                                    }
                                    m.options.width = next;
                                    this.recompute_ascii_image_preview();
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Slider::new(
                    "ascii-img-brightness",
                    (opts.brightness * 100.0).round(),
                    -100.0..=100.0,
                )
                .label("Brightness")
                .precision(0)
                .bipolar(true)
                .on_change({
                    let view = view.clone();
                    move |val, _, cx| {
                        let next = (val.round() / 100.0).clamp(-1.0, 1.0);
                        view.update(cx, |this, cx| {
                            if let Some(m) = this.ascii.image_modal.as_mut() {
                                if (m.options.brightness - next).abs() < 0.0001 {
                                    return;
                                }
                                m.options.brightness = next;
                                this.recompute_ascii_image_preview();
                                cx.notify();
                            }
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
            )
            .child(
                Slider::new(
                    "ascii-img-contrast",
                    (opts.contrast * 100.0).round(),
                    -100.0..=100.0,
                )
                .label("Contrast")
                .precision(0)
                .bipolar(true)
                .on_change({
                    let view = view.clone();
                    move |val, _, cx| {
                        let next = (val.round() / 100.0).clamp(-1.0, 1.0);
                        view.update(cx, |this, cx| {
                            if let Some(m) = this.ascii.image_modal.as_mut() {
                                if (m.options.contrast - next).abs() < 0.0001 {
                                    return;
                                }
                                m.options.contrast = next;
                                this.recompute_ascii_image_preview();
                                cx.notify();
                            }
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
            );

        if matches!(
            opts.charset,
            AsciiCharsetKind::Braille | AsciiCharsetKind::Edge
        ) {
            adj_section = adj_section.child(
                Slider::new(
                    "ascii-img-threshold",
                    (opts.threshold * 100.0).round(),
                    0.0..=100.0,
                )
                .label("Threshold")
                .unit("%")
                .precision(0)
                .on_change({
                    let view = view.clone();
                    move |val, _, cx| {
                        let next = (val.round() / 100.0).clamp(0.0, 1.0);
                        view.update(cx, |this, cx| {
                            if let Some(m) = this.ascii.image_modal.as_mut() {
                                if (m.options.threshold - next).abs() < 0.0001 {
                                    return;
                                }
                                m.options.threshold = next;
                                this.recompute_ascii_image_preview();
                                cx.notify();
                            }
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
            );
        }

        let mut right_col = div()
            .id("ascii-img-controls-scroll")
            .w(px(268.0))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&modal.controls_scroll)
            .on_scroll(|_, window, cx| {
                cx.stop_propagation();
                window.refresh();
            })
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(source_row)
            .child(charset_section)
            .child(adj_section);

        if opts.charset != AsciiCharsetKind::Edge {
            let dither_index = match opts.dither {
                AsciiDither::None => 0,
                AsciiDither::Bayer4x4 => 1,
                AsciiDither::FloydSteinberg => 2,
            };
            right_col = right_col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        UiText::new("Dithering")
                            .xs()
                            .muted()
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        SegmentedControl::new(
                            "ascii-img-dither",
                            vec![
                                SegmentedOption::new("None"),
                                SegmentedOption::new("Bayer"),
                                SegmentedOption::new("Floyd"),
                            ],
                            dither_index,
                        )
                        .fill(true)
                        .on_select({
                            let view = view.clone();
                            move |idx, _, cx| {
                                let dither = match idx {
                                    1 => AsciiDither::Bayer4x4,
                                    2 => AsciiDither::FloydSteinberg,
                                    _ => AsciiDither::None,
                                };
                                view.update(cx, |this, cx| {
                                    if let Some(m) = this.ascii.image_modal.as_mut() {
                                        m.options.dither = dither;
                                        this.recompute_ascii_image_preview();
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                    ),
            );
        }

        let mut options_card = div()
            .w_full()
            .p(px(10.0))
            .rounded(small_radius)
            .bg(field_bg)
            .border_1()
            .border_color(field_border)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        UiText::new("Invert colors")
                            .xs()
                            .primary()
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Switch::new("ascii-img-invert", opts.invert)
                            .on_toggle({
                                let view = view.clone();
                                move |checked, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if let Some(m) = this.ascii.image_modal.as_mut() {
                                            m.options.invert = checked;
                                            this.recompute_ascii_image_preview();
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        if is_existing {
            options_card = options_card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        UiText::new("Resize board to fit")
                            .xs()
                            .primary()
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Switch::new("ascii-img-resize", opts.resize_board)
                            .on_toggle({
                                let view = view.clone();
                                move |checked, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if let Some(m) = this.ascii.image_modal.as_mut() {
                                            m.options.resize_board = checked;
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        }
        right_col = right_col.child(options_card);

        let body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(12.0))
            .child(left_col)
            .child(right_col);

        let cancel_btn = Button::new("Cancel")
            .id("ascii-img-cancel")
            .ghost()
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.ascii.image_modal = None;
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let apply_btn = Button::new(if is_existing {
            "Apply"
        } else {
            "Create Artboard"
        })
        .id("ascii-img-apply")
        .primary()
        .disabled(!has_preview)
        .on_click({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    this.apply_ascii_image_modal(cx);
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        Some(
            Modal::new("Image to ASCII")
                .id("ascii-image-modal")
                .icon("photo-spark")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(m) = this.ascii.image_modal.as_mut() {
                                m.geometry = Some(geometry);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.image_modal = None;
                            cx.notify();
                        });
                    }
                })
                .leading(
                    UiText::new(footer_summary)
                        .xs()
                        .muted()
                        .theme(theme.clone())
                        .density(density),
                )
                .action(cancel_btn)
                .action(apply_btn)
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    pub(super) fn ascii_stamps_modal_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.ascii.stamps_modal_open {
            return None;
        }
        let id = self.active_ascii_id()?;
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return None;
        };
        let view = cx.entity();
        let tab = self.ascii.stamps_modal_tab;
        let active_style = self.ascii.box_style;
        let geometry = self.ascii.stamps_modal_geometry.unwrap_or_else(|| {
            ModalGeometry::centered(
                viewport,
                size(px(460.0), px(480.0)),
                size(px(340.0), px(320.0)),
            )
        });

        let tabs = SegmentedControl::new(
            "ascii-stamps-tabs",
            vec![
                SegmentedOption::new("UI Stamps"),
                SegmentedOption::new("BIG Banner"),
            ],
            if tab == AsciiStampsTab::Stamps { 0 } else { 1 },
        )
        .on_select({
            let view = view.clone();
            move |idx, _, cx| {
                view.update(cx, |this, cx| {
                    this.ascii.stamps_modal_tab = if idx == 0 {
                        AsciiStampsTab::Stamps
                    } else {
                        AsciiStampsTab::Banner
                    };
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        let content: AnyElement = match tab {
            AsciiStampsTab::Stamps => {
                let mut list = Column::new()
                    .fill()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density);
                for stamp in ALL_ASCII_UI_STAMPS {
                    let preview_text = {
                        let mut scratch = AsciiArtboard::new();
                        let sw = stamp
                            .lines
                            .iter()
                            .map(|l| l.chars().count())
                            .max()
                            .unwrap_or(1)
                            .max(4);
                        let sh = stamp.lines.len().max(1);
                        scratch.resize_grid(sw, sh);
                        stamp_ascii_ui(&mut scratch, 0, 0, stamp, active_style);
                        scratch.copy_text_raw()
                    };
                    let stamp_id = stamp.id;
                    let card = div()
                        .id(SharedString::from(format!("ascii-stamp-card-{stamp_id}")))
                        .cursor_pointer()
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    let Some(st) = find_ascii_ui_stamp(stamp_id) else {
                                        return;
                                    };
                                    let sel = this
                                        .ascii
                                        .selection
                                        .filter(|(sid, _, _)| Some(*sid) == this.active_ascii_id())
                                        .map(|(_, a, b)| (a.0.min(b.0), a.1.min(b.1)));
                                    let style = this.ascii.box_style;
                                    let Some(oid) = this.active_ascii_id() else {
                                        return;
                                    };
                                    let Some(Payload::AsciiArtboard(mut board)) =
                                        this.session.document().object_payload(oid)
                                    else {
                                        return;
                                    };
                                    let (ox, oy) = sel.unwrap_or((1, 1));
                                    let lid = board.add_layer(
                                        st.label,
                                        AsciiLayerKind::Stamp {
                                            x: ox as i32,
                                            y: oy as i32,
                                            stamp_id: st.id.to_string(),
                                            style,
                                            fill: AsciiFill::Blank,
                                        },
                                    );
                                    let _ = this.session.exec(SetAsciiArtboard {
                                        id: oid,
                                        ascii: board,
                                        coalesce: false,
                                    });
                                    this.ascii.select_single_layer(oid, lid);
                                    this.ascii.selection = None;
                                    this.ascii.tool = AsciiEditTool::Select;
                                    this.show_toast(
                                        SnackbarKind::Info,
                                        format!("Stamped {} layer", st.label),
                                        cx,
                                    );
                                    cx.notify();
                                });
                            }
                        })
                        .child(
                            Frame::small()
                                .surface(SurfaceKind::Panel)
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    Column::new()
                                        .fill()
                                        .gap_small()
                                        .theme(theme.clone())
                                        .density(density)
                                        .child(
                                            UiText::new(format!("{} · {}", stamp.label, stamp.category))
                                                .xs()
                                                .muted()
                                                .theme(theme.clone())
                                                .density(density),
                                        )
                                        .child(
                                            div()
                                                .font_family(MONO_FONT_FAMILY)
                                                .text_size(px(10.0))
                                                .line_height(px(12.0))
                                                .text_color(to_hsla(theme.text.primary))
                                                .whitespace_nowrap()
                                                .children(
                                                    preview_text
                                                        .lines()
                                                        .map(|l| div().child(l.to_string())),
                                                ),
                                        ),
                                ),
                        );
                    list = list.child(card);
                }
                div()
                    .id("ascii-stamps-scroll")
                    .w_full()
                    .h(px(360.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.ascii.stamps_modal_scroll)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(list)
                    .into_any_element()
            }
            AsciiStampsTab::Banner => {
                let text = self.ascii.banner_text.clone();
                let font = self.ascii.banner_font;
                let preview_lines = render_ascii_banner(&text, font);
                let target_origin = self
                    .ascii
                    .selection
                    .filter(|(sid, _, _)| *sid == id)
                    .map(|(_, a, b)| (a.0.min(b.0), a.1.min(b.1)))
                    .unwrap_or((1, 1));
                let _ = ascii.grid_width;

                let mut font_row = Row::new()
                    .fill()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density);
                for f in AsciiBannerFont::ALL {
                    font_row = font_row.child(
                        Button::new(f.label())
                            .id(SharedString::from(format!("ascii-banner-font-{}", f.as_str())))
                            .small()
                            .ghost()
                            .selected(f == font)
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.ascii.banner_font = f;
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    );
                }

                let banner_preview = Frame::small()
                    .surface(SurfaceKind::Panel)
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        div()
                            .w_full()
                            .min_h(px(120.0))
                            .overflow_hidden()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(10.0))
                            .line_height(px(12.0))
                            .text_color(to_hsla(theme.text.primary))
                            .whitespace_nowrap()
                            .children(preview_lines.into_iter().map(|l| div().child(l))),
                    );

                Column::new()
                    .fill()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        TextInput::new("ascii-banner-text", text.clone())
                            .placeholder("Type banner text (e.g. DUCKX)")
                            .on_change({
                                let view = view.clone();
                                move |val, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.ascii.banner_text = val;
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(font_row)
                    .child(banner_preview)
                    .child(
                        Row::new()
                            .fill()
                            .align_center(true)
                            .theme(theme.clone())
                            .density(density)
                            .child(div().flex_1())
                            .child(
                                Button::new("Stamp Banner")
                                    .id("ascii-banner-stamp")
                                    .primary()
                                    .disabled(text.trim().is_empty())
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                let txt = this.ascii.banner_text.clone();
                                                let fnt = this.ascii.banner_font;
                                                let Some(oid) = this.active_ascii_id() else {
                                                    return;
                                                };
                                                let Some(Payload::AsciiArtboard(mut board)) =
                                                    this.session.document().object_payload(oid)
                                                else {
                                                    return;
                                                };
                                                let lid = board.add_layer(
                                                    "Banner",
                                                    AsciiLayerKind::Text {
                                                        x: target_origin.0 as i32,
                                                        y: target_origin.1 as i32,
                                                        width: 0,
                                                        text: txt,
                                                        align: AsciiTextAlign::Left,
                                                        banner_font: Some(fnt),
                                                    },
                                                );
                                                let _ = this.session.exec(SetAsciiArtboard {
                                                    id: oid,
                                                    ascii: board,
                                                    coalesce: false,
                                                });
                                                this.ascii.select_single_layer(oid, lid);
                                                this.ascii.selection = None;
                                                this.ascii.tool = AsciiEditTool::Select;
                                                this.show_toast(
                                                    SnackbarKind::Info,
                                                    "Added BIG Banner layer",
                                                    cx,
                                                );
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    )
                    .into_any_element()
            }
        };

        let body = Column::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(tabs)
            .child(content);

        Some(
            Modal::new("ASCII Stamps & Banner")
                .id("ascii-stamps-modal")
                .icon("components")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.stamps_modal_geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.stamps_modal_open = false;
                            cx.notify();
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    pub(super) fn ascii_layers_modal_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.ascii.layers_modal_open {
            return None;
        }
        let id = self.active_ascii_id()?;
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return None;
        };
        let view = cx.entity();
        let layer_count = ascii.layers.len();
        let geometry = self.ascii.layers_modal_geometry.unwrap_or_else(|| {
            let preferred = size(px(288.0), px(380.0));
            let min_size = size(px(240.0), px(220.0));
            let pad = px(chrome_layout::CHROME_GAP);
            let right_inset = if self.chrome.assets_open {
                px(chrome_layout::ASSETS_PANEL_WIDTH) + pad
            } else {
                pad + px(density.sizes().button_sm) + pad
            };
            let min_w = min_size.width.max(px(1.0));
            let min_h = min_size.height.max(px(1.0));
            let max_w = (viewport.width - right_inset - pad).max(min_w);
            let max_h = (viewport.height - pad * 2.0).max(min_h);
            let modal_size = size(
                preferred.width.clamp(min_w, max_w),
                preferred.height.clamp(min_h, max_h),
            );
            let position = point(
                (viewport.width - modal_size.width - right_inset).max(px(0.0)),
                ((viewport.height - modal_size.height) * 0.5).max(px(0.0)),
            );
            ModalGeometry::new(position, modal_size).min_size(size(min_w, min_h))
        });

        let accent_border = to_hsla(theme.accent);
        let accent_bg = to_hsla(theme.accent.opacity(0.1));
        let sizes = theme.control_sizes(density);

        let mut list = Column::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density);

        if ascii.layers.is_empty() {
            list = list.child(
                div().p(px(16.0)).child(
                    UiText::new("No layers yet. Draw a shape, text, arrow, or stamp to create one.")
                        .xs()
                        .muted()
                        .theme(theme.clone())
                        .density(density),
                ),
            );
        } else {
            for (idx, layer) in ascii.layers.iter().enumerate().rev() {
                let lid = layer.id;
                let is_sel = self.ascii.is_layer_selected(id, lid);
                let visible = layer.visible;
                let locked = layer.locked;
                let label: SharedString = layer.name.clone().into();
                let icon = layer.kind_icon();
                let drag_payload = AsciiLayerDrag {
                    board_id: id,
                    layer_id: lid,
                    from_index: idx,
                    label: label.clone(),
                    icon,
                    theme: theme.clone(),
                    density,
                };
                let grip = (layer_count > 1).then(|| {
                    div()
                        .id(SharedString::from(format!("ascii-layer-drag-{lid}")))
                        .flex_shrink_0()
                        .cursor_grab()
                        .on_drag(drag_payload.clone(), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Icon::new("grip-vertical")
                                .size(px(sizes.icon_xs))
                                .color(theme.text.muted)
                                .theme(theme.clone()),
                        )
                });

                let row_shell = div()
                    .id(SharedString::from(format!("ascii-layer-shell-{lid}")))
                    .w_full()
                    .flex_shrink_0()
                    .p(px(theme.frame.gap(FrameTier::Small) + 2.0))
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .bg(to_hsla(if is_sel {
                        theme.field.bg
                    } else {
                        theme.field.bg.opacity(0.45)
                    }))
                    .border_1()
                    .border_color(if is_sel {
                        accent_border
                    } else {
                        to_hsla(theme.border)
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Small)))
                    .when(layer_count > 1, |shell| {
                        shell
                            .drag_over::<AsciiLayerDrag>(move |style, drag, _, _| {
                                if drag.board_id == id && drag.from_index != idx {
                                    style.border_color(accent_border).bg(accent_bg)
                                } else {
                                    style
                                }
                            })
                            .on_drop::<AsciiLayerDrag>({
                                let view = view.clone();
                                move |drag, _, cx| {
                                    if drag.board_id == id && drag.from_index != idx {
                                        view.update(cx, |this, cx| {
                                            this.reorder_ascii_layer(drag.layer_id, idx, cx);
                                        });
                                    }
                                }
                            })
                    })
                    .when_some(grip, |shell, g| shell.child(g))
                    .child(
                        div()
                            .id(SharedString::from(format!("ascii-layer-row-{lid}")))
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .when(layer_count > 1, |d| {
                                d.on_drag(drag_payload, |drag, _, _, cx| {
                                    cx.new(|_| drag.clone())
                                })
                            })
                            .on_click({
                                let view = view.clone();
                                move |ev, window, cx| {
                                    let shift = ev.modifiers().shift || window.modifiers().shift;
                                    view.update(cx, |this, cx| {
                                        if this.session.context().mode() != EditorMode::EditAscii {
                                            this.enter_ascii_edit_mode(id);
                                        }
                                        if shift {
                                            this.ascii.toggle_layer(id, lid);
                                        } else {
                                            this.ascii.select_single_layer(id, lid);
                                        }
                                        this.ascii.selection = None;
                                        this.ascii.tool = AsciiEditTool::Select;
                                        cx.notify();
                                    });
                                }
                            })
                            .child(
                                Icon::new(icon)
                                    .size(px(density.sizes().icon_small))
                                    .color(if is_sel {
                                        theme.accent
                                    } else {
                                        theme.text.secondary
                                    })
                                    .theme(theme.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .child(
                                        UiText::new(label)
                                            .xs()
                                            .theme(theme.clone())
                                            .density(density),
                                    )
                                    .child(
                                        UiText::new(layer.summary())
                                            .xs()
                                            .muted()
                                            .theme(theme.clone())
                                            .density(density),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                Button::new("")
                                    .id(SharedString::from(format!("ascii-layer-vis-{lid}")))
                                    .icon(if visible { "eye" } else { "eye-off" })
                                    .small()
                                    .ghost()
                                    .tooltip(if visible { "Hide layer" } else { "Show layer" })
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_active_ascii(cx, |board| {
                                                    if let Some(l) = board.layer_mut(lid) {
                                                        l.visible = !l.visible;
                                                        board.recompute_cells();
                                                    }
                                                });
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                Button::new("")
                                    .id(SharedString::from(format!("ascii-layer-lock-{lid}")))
                                    .icon(if locked { "lock" } else { "lock-open" })
                                    .small()
                                    .ghost()
                                    .tooltip(if locked { "Unlock layer" } else { "Lock layer" })
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_active_ascii(cx, |board| {
                                                    if let Some(l) = board.layer_mut(lid) {
                                                        l.locked = !l.locked;
                                                    }
                                                });
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                Button::new("")
                                    .id(SharedString::from(format!("ascii-layer-rm-{lid}")))
                                    .icon("x")
                                    .small()
                                    .ghost()
                                    .tooltip("Remove layer")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_active_ascii(cx, |board| {
                                                    if board.remove_layer(lid) {
                                                        board.recompute_cells();
                                                    }
                                                });
                                                if let Some((oid, mut ids)) =
                                                    this.ascii.selected_layers.take()
                                                {
                                                    ids.retain(|&x| oid != id || x != lid);
                                                    this.ascii.select_layers(oid, ids);
                                                }
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    );
                list = list.child(row_shell);
            }
        }

        let footer = Row::new()
            .fill()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density)
            .child(
                Button::new("Flatten")
                    .id("ascii-layers-flatten")
                    .icon("layers-subtract")
                    .small()
                    .ghost()
                    .disabled(ascii.layers.is_empty())
                    .tooltip("Flatten all layers to raw characters")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.ascii.clear_selected_layers();
                                this.edit_active_ascii(cx, |board| {
                                    board.flatten_layers();
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(div().flex_1());

        let body = Column::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .id("ascii-layers-scroll")
                    .w_full()
                    .h(px(280.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.ascii.layers_modal_scroll)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(list),
            )
            .child(footer);

        Some(
            Modal::new("ASCII Layers")
                .id("ascii-layers-modal")
                .icon("stack-2")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.layers_modal_geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.layers_modal_open = false;
                            cx.notify();
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }
}

#[derive(Clone)]
struct AsciiLayerDrag {
    board_id: ObjectId,
    layer_id: u32,
    from_index: usize,
    label: SharedString,
    icon: &'static str,
    theme: Theme,
    density: Density,
}

impl gpui::Render for AsciiLayerDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let sizes = self.theme.control_sizes(self.density);
        Frame::small()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .align_center()
            .theme(self.theme.clone())
            .density(self.density)
            .child(
                Icon::new("grip-vertical")
                    .size(px(sizes.icon_xs))
                    .color(self.theme.text.muted)
                    .theme(self.theme.clone()),
            )
            .child(
                Icon::new(self.icon)
                    .size(px(sizes.icon_xs))
                    .color(self.theme.text.secondary)
                    .theme(self.theme.clone()),
            )
            .child(
                UiText::new(self.label.clone())
                    .xs()
                    .semibold()
                    .primary()
                    .truncate()
                    .theme(self.theme.clone()),
            )
    }
}

const ASCII_FILL_GRID_CHARS: &[char] = &[
    '█', '▓', '▒', '░', '▄', '▀', '▌', '▐', '@', '#', '%', '&', '*', '+', '=', '-', ':', '.', '·',
    '•', '◦', '°', ',', '\'', '/', '\\', 'X', 'x', '~', '^', '_', '|', '▪', '▫', '■', '□', '◆',
    '◇', '●', '○',
];

const ASCII_GRADIENT_PRESETS: &[(&str, &str)] = &[
    ("█▓▒░ ", "█▓▒░␠"),
    ("█▓▒░", "█▓▒░"),
    ("@#*+:. ", "@#*+:.␠"),
    ("●◉○· ", "●◉○·␠"),
    ("▓▒░·", "▓▒░·"),
    ("#=+-.", "#=+-."),
];

impl Editor {
    pub(crate) fn set_selected_ascii_layer_fill(
        &mut self,
        next: AsciiFill,
        cx: &mut Context<Self>,
    ) {
        if next.is_gradient() {
            self.ascii.last_gradient_fill = next.clone();
        } else if next != AsciiFill::None {
            self.ascii.last_solid_fill = next.clone();
        }
        self.edit_selected_ascii_layer(false, cx, |l| match &mut l.kind {
            AsciiLayerKind::Rect { fill, .. }
            | AsciiLayerKind::Ellipse { fill, .. }
            | AsciiLayerKind::Diamond { fill, .. }
            | AsciiLayerKind::Table { fill, .. }
            | AsciiLayerKind::Stamp { fill, .. } => {
                *fill = next.clone();
            }
            _ => {}
        });
    }
}

pub(crate) fn build_ascii_fill_picker_content(
    view: gpui::Entity<Editor>,
    cur_fill: AsciiFill,
    mode: AsciiFillPickerMode,
    selected_stop: usize,
    last_solid_fill: AsciiFill,
    last_gradient_fill: AsciiFill,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let accent_border = to_hsla(theme.accent);
    let accent_bg = to_hsla(theme.accent.opacity(0.16));
    let field_bg = to_hsla(theme.field.bg);
    let field_border = to_hsla(theme.field.border);
    let text_primary = to_hsla(theme.text.primary);
    let hover_bg = to_hsla(theme.field.hover_bg);

    let mode_index = match mode {
        AsciiFillPickerMode::Solid => 0,
        AsciiFillPickerMode::Gradient => 1,
    };

    let mode_switcher = SegmentedControl::new(
        "ascii-fill-mode",
        vec![
            SegmentedOption::new("Solid"),
            SegmentedOption::new("Gradient"),
        ],
        mode_index,
    )
    .on_select({
        let view = view.clone();
        let last_solid_fill = last_solid_fill.clone();
        let last_gradient_fill = last_gradient_fill.clone();
        let cur_fill_is_grad = cur_fill.is_gradient();
        move |idx, _, cx| {
            let last_solid = last_solid_fill.clone();
            let last_grad = last_gradient_fill.clone();
            view.update(cx, |this, cx| {
                if idx == 1 {
                    this.ascii.fill_picker_mode = AsciiFillPickerMode::Gradient;
                    if !cur_fill_is_grad {
                        this.set_selected_ascii_layer_fill(last_grad, cx);
                    } else {
                        cx.notify();
                    }
                } else {
                    this.ascii.fill_picker_mode = AsciiFillPickerMode::Solid;
                    if cur_fill_is_grad {
                        this.set_selected_ascii_layer_fill(last_solid, cx);
                    } else {
                        cx.notify();
                    }
                }
            });
        }
    })
    .theme(theme.clone())
    .density(density);

    let none_btn = Button::icon_square("ban")
        .id("ascii-fill-none-btn")
        .small()
        .ghost()
        .selected(cur_fill == AsciiFill::None)
        .tooltip("No fill (Transparent)")
        .on_click({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    this.set_selected_ascii_layer_fill(AsciiFill::None, cx);
                });
            }
        })
        .theme(theme.clone())
        .density(density);

    let header = Row::new()
        .fill()
        .gap_small()
        .align_center(true)
        .theme(theme.clone())
        .density(density)
        .child(div().flex_1().min_w(px(0.0)).child(mode_switcher))
        .child(none_btn);

    let mut body = Column::new()
        .fill()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(header);

    match mode {
        AsciiFillPickerMode::Solid => {
            let blank_btn = Button::new("Blank (mask)")
                .id("ascii-fill-blank-btn")
                .icon("space")
                .small()
                .ghost()
                .selected(cur_fill == AsciiFill::Blank)
                .tooltip("Opaque space mask (hides lower layers)")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.set_selected_ascii_layer_fill(AsciiFill::Blank, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);

            let preview_badge = div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(theme.frame.radius(FrameTier::Small)))
                .bg(field_bg)
                .border_1()
                .border_color(field_border)
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(12.0))
                .text_color(text_primary)
                .child(cur_fill.preview());

            body = body.child(
                Row::new()
                    .fill()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(blank_btn)
                    .child(div().flex_1())
                    .child(preview_badge),
            );

            let active_ch = match cur_fill {
                AsciiFill::Char { ch } => Some(ch),
                _ => None,
            };
            let grid = build_ascii_fill_char_grid(
                "solid",
                ASCII_FILL_GRID_CHARS,
                active_ch,
                false,
                accent_border,
                accent_bg,
                field_bg,
                field_border,
                hover_bg,
                text_primary,
                theme,
                {
                    let view = view.clone();
                    move |ch, cx| {
                        view.update(cx, |this, cx| {
                            this.set_selected_ascii_layer_fill(AsciiFill::Char { ch }, cx);
                        });
                    }
                },
            );
            body = body.child(grid);
        }
        AsciiFillPickerMode::Gradient => {
            let (ramp, direction, reverse) = match &cur_fill {
                AsciiFill::Gradient {
                    ramp,
                    direction,
                    reverse,
                } => (ramp.clone(), *direction, *reverse),
                _ => match &last_gradient_fill {
                    AsciiFill::Gradient {
                        ramp,
                        direction,
                        reverse,
                    } => (ramp.clone(), *direction, *reverse),
                    _ => (
                        "█▓▒░ ".to_string(),
                        duckx_core::AsciiGradientDirection::Horizontal,
                        false,
                    ),
                },
            };
            let mut stops: Vec<char> = ramp.chars().collect();
            if stops.is_empty() {
                stops = vec!['█', '▓', '▒', '░', ' '];
            }
            let active_stop = selected_stop.min(stops.len().saturating_sub(1));
            let active_fill = AsciiFill::Gradient {
                ramp: stops.iter().collect(),
                direction,
                reverse,
            };

            // 1D live preview strip (24 cells).
            let strip_text: String = (0..24)
                .filter_map(|i| {
                    let mut t = i as f32 / 23.0;
                    if reverse {
                        t = 1.0 - t;
                    }
                    let n = stops.len();
                    let idx = (t * n as f32).floor().clamp(0.0, (n - 1) as f32) as usize;
                    stops.get(idx).copied()
                })
                .collect();
            body = body.child(
                div()
                    .w_full()
                    .h(px(28.0))
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .bg(field_bg)
                    .border_1()
                    .border_color(field_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(13.0))
                    .text_color(text_primary)
                    .whitespace_nowrap()
                    .child(strip_text),
            );

            // Direction buttons + Reverse toggle.
            let mut dir_row = Row::new()
                .fill()
                .gap_small()
                .align_center(true)
                .theme(theme.clone())
                .density(density);
            for dir in duckx_core::AsciiGradientDirection::ALL {
                let ramp_c: String = stops.iter().collect();
                let view = view.clone();
                dir_row = dir_row.child(
                    Button::icon_square(dir.icon())
                        .id(SharedString::from(format!("ascii-grad-dir-{}", dir.as_str())))
                        .small()
                        .ghost()
                        .selected(direction == dir)
                        .tooltip(dir.label())
                        .on_click(move |_, cx| {
                            let next = AsciiFill::Gradient {
                                ramp: ramp_c.clone(),
                                direction: dir,
                                reverse,
                            };
                            view.update(cx, |this, cx| {
                                this.set_selected_ascii_layer_fill(next, cx);
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                );
            }
            dir_row = dir_row.child(div().flex_1()).child({
                let ramp_c: String = stops.iter().collect();
                let view = view.clone();
                Button::icon_square("arrows-left-right")
                    .id("ascii-grad-reverse")
                    .small()
                    .ghost()
                    .selected(reverse)
                    .tooltip("Reverse gradient")
                    .on_click(move |_, cx| {
                        let next = AsciiFill::Gradient {
                            ramp: ramp_c.clone(),
                            direction,
                            reverse: !reverse,
                        };
                        view.update(cx, |this, cx| {
                            this.set_selected_ascii_layer_fill(next, cx);
                        });
                    })
                    .theme(theme.clone())
                    .density(density)
            });
            body = body.child(dir_row);

            // Stop editor row.
            let mut stops_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.0));
            for (idx, &ch) in stops.iter().enumerate() {
                let is_sel = idx == active_stop;
                let label = if ch == ' ' {
                    "␠".to_string()
                } else {
                    ch.to_string()
                };
                let view = view.clone();
                stops_row = stops_row.child(
                    div()
                        .id(SharedString::from(format!("ascii-grad-stop-{idx}")))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(theme.frame.radius(FrameTier::Small)))
                        .bg(if is_sel { accent_bg } else { field_bg })
                        .border_1()
                        .border_color(if is_sel { accent_border } else { field_border })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(12.0))
                        .text_color(text_primary)
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                this.ascii.fill_gradient_stop = idx;
                                cx.notify();
                            });
                        })
                        .child(label),
                );
            }
            let can_add = stops.len() < 8;
            let can_remove = stops.len() > 2;
            let stops_for_add = stops.clone();
            let stops_for_rm = stops.clone();
            stops_row = stops_row
                .child(div().flex_1())
                .child(
                    Button::icon_square("plus")
                        .id("ascii-grad-stop-add")
                        .small()
                        .ghost()
                        .disabled(!can_add)
                        .tooltip("Add gradient stop")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                if !can_add {
                                    return;
                                }
                                let mut next_stops = stops_for_add.clone();
                                let insert_at = (active_stop + 1).min(next_stops.len());
                                let copy_ch = next_stops.get(active_stop).copied().unwrap_or('░');
                                next_stops.insert(insert_at, copy_ch);
                                let next = AsciiFill::Gradient {
                                    ramp: next_stops.into_iter().collect(),
                                    direction,
                                    reverse,
                                };
                                view.update(cx, |this, cx| {
                                    this.ascii.fill_gradient_stop = insert_at;
                                    this.set_selected_ascii_layer_fill(next, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::icon_square("x")
                        .id("ascii-grad-stop-rm")
                        .small()
                        .ghost()
                        .disabled(!can_remove)
                        .tooltip("Remove selected stop")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                if !can_remove {
                                    return;
                                }
                                let mut next_stops = stops_for_rm.clone();
                                next_stops.remove(active_stop);
                                let next_sel =
                                    active_stop.min(next_stops.len().saturating_sub(1));
                                let next = AsciiFill::Gradient {
                                    ramp: next_stops.into_iter().collect(),
                                    direction,
                                    reverse,
                                };
                                view.update(cx, |this, cx| {
                                    this.ascii.fill_gradient_stop = next_sel;
                                    this.set_selected_ascii_layer_fill(next, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                );
            body = body.child(stops_row);

            // Preset pills.
            let mut preset_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.0));
            for (idx, (preset_ramp, label)) in ASCII_GRADIENT_PRESETS.iter().copied().enumerate() {
                let is_cur = active_fill == AsciiFill::Gradient {
                    ramp: preset_ramp.to_string(),
                    direction,
                    reverse,
                };
                let view = view.clone();
                preset_row = preset_row.child(
                    div()
                        .id(SharedString::from(format!("ascii-grad-preset-{idx}")))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(theme.frame.radius(FrameTier::Small)))
                        .bg(if is_cur { accent_bg } else { field_bg })
                        .border_1()
                        .border_color(if is_cur { accent_border } else { field_border })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(11.0))
                        .text_color(text_primary)
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let next = AsciiFill::Gradient {
                                ramp: preset_ramp.to_string(),
                                direction,
                                reverse,
                            };
                            view.update(cx, |this, cx| {
                                this.ascii.fill_gradient_stop = 0;
                                this.set_selected_ascii_layer_fill(next, cx);
                            });
                        })
                        .child(label),
                );
            }
            body = body.child(preset_row);

            // Character grid edits the currently selected stop.
            let active_ch = stops.get(active_stop).copied();
            let stops_for_grid = stops.clone();
            let grid = build_ascii_fill_char_grid(
                "grad",
                ASCII_FILL_GRID_CHARS,
                active_ch,
                true,
                accent_border,
                accent_bg,
                field_bg,
                field_border,
                hover_bg,
                text_primary,
                theme,
                {
                    let view = view.clone();
                    move |ch, cx| {
                        let mut next_stops = stops_for_grid.clone();
                        if let Some(slot) = next_stops.get_mut(active_stop) {
                            *slot = ch;
                        }
                        let next = AsciiFill::Gradient {
                            ramp: next_stops.into_iter().collect(),
                            direction,
                            reverse,
                        };
                        view.update(cx, |this, cx| {
                            this.set_selected_ascii_layer_fill(next, cx);
                        });
                    }
                },
            );
            body = body.child(grid);
        }
    }

    div()
        .w(px(268.0))
        .child(
            Frame::small()
                .transparent()
                .theme(theme.clone())
                .density(density)
                .child(body),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn build_ascii_fill_char_grid(
    prefix: &'static str,
    chars: &[char],
    active: Option<char>,
    include_space: bool,
    accent_border: gpui::Hsla,
    accent_bg: gpui::Hsla,
    field_bg: gpui::Hsla,
    field_border: gpui::Hsla,
    hover_bg: gpui::Hsla,
    text_primary: gpui::Hsla,
    theme: &Theme,
    on_pick: impl Fn(char, &mut gpui::App) + Clone + 'static,
) -> AnyElement {
    let radius = px(theme.frame.radius(FrameTier::Small));
    let mut grid = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(4.0));
    for (idx, &ch) in chars.iter().enumerate() {
        let is_sel = active == Some(ch);
        let on_pick = on_pick.clone();
        grid = grid.child(
            div()
                .id(SharedString::from(format!("ascii-fill-grid-{prefix}-{idx}")))
                .w(px(27.0))
                .h(px(27.0))
                .rounded(radius)
                .bg(if is_sel { accent_bg } else { field_bg })
                .border_1()
                .border_color(if is_sel { accent_border } else { field_border })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| if is_sel { s } else { s.bg(hover_bg) })
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(13.0))
                .text_color(text_primary)
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    on_pick(ch, cx);
                })
                .child(ch.to_string()),
        );
    }
    if include_space {
        let is_sel = active == Some(' ');
        grid = grid.child(
            div()
                .id(SharedString::from(format!("ascii-fill-grid-{prefix}-sp")))
                .w(px(27.0))
                .h(px(27.0))
                .rounded(radius)
                .bg(if is_sel { accent_bg } else { field_bg })
                .border_1()
                .border_color(if is_sel { accent_border } else { field_border })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| if is_sel { s } else { s.bg(hover_bg) })
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(13.0))
                .text_color(text_primary)
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    on_pick(' ', cx);
                })
                .child("␠"),
        );
    }
    grid.into_any_element()
}
