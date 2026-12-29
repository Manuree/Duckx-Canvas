//! Pure editor helper functions: geometry, hit-testing, shape building, and color conversion.

use super::*;
use duckx_core::{ImageInputSource, NodeParams, SocketKey};

pub(super) fn handle_keys(keys: GestureKeys) -> HandleKeys {
    HandleKeys {
        shift: keys.shift,
        control: keys.control,
        alt: keys.alt,
    }
}

pub(super) fn resize_handle(handle: ScaleHandle) -> ResizeHandle {
    match handle {
        ScaleHandle::North => ResizeHandle::North,
        ScaleHandle::East => ResizeHandle::East,
        ScaleHandle::South => ResizeHandle::South,
        ScaleHandle::West => ResizeHandle::West,
        ScaleHandle::NorthWest => ResizeHandle::NorthWest,
        ScaleHandle::NorthEast => ResizeHandle::NorthEast,
        ScaleHandle::SouthEast => ResizeHandle::SouthEast,
        ScaleHandle::SouthWest => ResizeHandle::SouthWest,
    }
}

pub(super) fn line_endpoint(endpoint: CanvasLineEndpoint) -> LineEndpoint {
    match endpoint {
        CanvasLineEndpoint::Start => LineEndpoint::Start,
        CanvasLineEndpoint::End => LineEndpoint::End,
    }
}

pub(super) fn object_key(id: ObjectId) -> SharedString {
    format!("{}:{}", id.index(), id.generation()).into()
}

pub(super) fn parse_object_key(key: &str) -> Option<ObjectId> {
    let (index, generation) = key.split_once(':')?;
    ObjectId::from_parts(index.parse().ok()?, generation.parse().ok()?)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ObjectInfoDetails {
    pub(super) rows: Vec<(SharedString, SharedString)>,
    pub(super) tags: Vec<SharedString>,
}

fn push_image_metadata(
    rows: &mut Vec<(SharedString, SharedString)>,
    tags: &mut Vec<SharedString>,
    meta: &duckx_render::ImageMetadata,
) {
    rows.push(("Format".into(), meta.format_label().into()));
    rows.push((
        "Size".into(),
        format!("{} × {}", meta.dimensions.0, meta.dimensions.1).into(),
    ));
    rows.push(("Channels".into(), meta.channel_summary().into()));
    tags.extend(meta.channel_labels().into_iter().map(SharedString::from));
}

pub(super) fn object_info_details(
    session: &Session,
    images: &mut ImageGallery,
    animated: Option<&crate::animated_images::AnimatedImageGallery>,
    sinks: &HashMap<ObjectId, super::nodes::SinkRuntimeState>,
) -> ObjectInfoDetails {
    let Some(id) = session.context().selection().active() else {
        return ObjectInfoDetails::default();
    };
    let Some(object) = session.document().object(id) else {
        return ObjectInfoDetails::default();
    };
    let payload = session.document().payload_ref(object.payload());
    let kind = match payload {
        Some(Payload::Path(_)) => "Path",
        Some(Payload::Image(_)) => "Image",
        Some(Payload::AnimatedImage(_)) => "Animation",
        Some(Payload::Svg(_)) => "SVG",
        Some(Payload::Text(_)) => "Text",
        Some(Payload::Draw(_)) => "Draw",
        Some(Payload::Line(line)) => {
            if line.arrow_start || line.arrow_end {
                "Arrow"
            } else {
                "Line"
            }
        }
        Some(Payload::CodeBlock(_)) => "Code",
        Some(Payload::Markdown(_)) => "Markdown",
        Some(Payload::Bookmark(_)) => "Bookmark",
        Some(Payload::ColorPalette(_)) => "Color Palette",
        Some(Payload::PluginObject(obj)) => obj.display_title(),
        Some(Payload::TodoList(_)) => "Todo List",
        Some(Payload::ScheduledTasks(_)) => "Scheduled Tasks",
        Some(Payload::AsciiArtboard(_)) => "Ascii Artboard",
        Some(Payload::ComicGrid(_)) => "Comic Grid",
        Some(Payload::CopyFiles(_)) => "Copy Files",
        Some(Payload::Frame(_)) => "Container",
        Some(Payload::Group(_)) => "Group",
        Some(Payload::Node(n)) => n.kind().default_title(),
        Some(Payload::Flow(_)) => "Flow",
        Some(Payload::Placeholder(_)) => "Damaged object",
        None => "Object",
    };
    let display_name = payload_display_name(payload).unwrap_or_else(|| object.name().to_string());
    let mut rows = vec![
        ("Name".into(), display_name.into()),
        ("Type".into(), kind.into()),
    ];
    let mut tags = Vec::new();
    match payload {
        Some(Payload::Image(img)) => {
            if let Some(bytes) = session.document().asset_bytes(img.asset)
                && let Some(meta) = images.image_metadata(img.asset, &bytes)
            {
                push_image_metadata(&mut rows, &mut tags, meta);
            } else if let Some((width, height)) = session.document().image_pixel_size(id) {
                rows.push(("Size".into(), format!("{width} × {height}").into()));
            }
        }
        Some(Payload::AnimatedImage(anim)) => {
            if let Some(bytes) = session.document().asset_bytes(anim.asset) {
                if let Some(meta) = images.image_metadata(anim.asset, &bytes) {
                    push_image_metadata(&mut rows, &mut tags, meta);
                } else if let Some((w, h)) = animated.and_then(|g| g.source_dimensions(anim.asset))
                {
                    rows.push(("Size".into(), format!("{w} × {h}").into()));
                } else {
                    rows.push((
                        "Size".into(),
                        format!(
                            "{} × {}",
                            anim.width.round() as i32,
                            anim.height.round() as i32
                        )
                        .into(),
                    ));
                }
                let frames = animated
                    .and_then(|g| g.frame_count(anim.asset))
                    .or_else(|| {
                        duckx_render::inspect_animation_frame_count(&bytes).map(|n| n as usize)
                    });
                if let Some(frames) = frames {
                    rows.push(("Frames".into(), format!("{frames}").into()));
                }
                if animated.is_some_and(|g| g.is_downsampled(anim.asset)) {
                    tags.push("Downsampled".into());
                }
            }
        }
        Some(Payload::CodeBlock(code)) => {
            let lang_id = duckx_core::normalize_code_language(code.language.as_ref());
            let label = duckx_core::CODE_LANGUAGES
                .iter()
                .find(|info| info.id == lang_id)
                .map(|info| info.label)
                .unwrap_or(code.language.as_ref());
            rows.push(("Language".into(), label.to_string().into()));
        }
        Some(Payload::Svg(svg)) => {
            rows.push((
                "Size".into(),
                format!(
                    "{} × {}",
                    svg.width.round() as i32,
                    svg.height.round() as i32
                )
                .into(),
            ));
        }
        Some(Payload::Node(node)) => match &node.params {
            NodeParams::ImageOutput(settings) => {
                rows.push(("Format".into(), settings.format.label().into()));
                let sink = sinks.get(&id);
                let dims = sink
                    .and_then(|s| s.full_dims.or(s.preview_dims))
                    .or_else(|| session.document().wired_image_pixel_size(id, SocketKey::IMAGE));
                if let Some((w, h)) = dims {
                    rows.push(("Size".into(), format!("{w} × {h}").into()));
                }
                if let Some(sink) = sink
                    && sink.preview_dims.is_some()
                {
                    let base = if sink.has_transparency { "RGBA" } else { "RGB" };
                    let base_count = if sink.has_transparency { 4 } else { 3 };
                    let total = base_count + sink.extra_channel_names.len();
                    let summary = if sink.extra_channel_names.is_empty() {
                        format!("{total} ch ({base})")
                    } else {
                        format!("{total} ch ({base} + {})", sink.extra_channel_names.len())
                    };
                    rows.push(("Channels".into(), summary.into()));
                    tags.extend(["R", "G", "B"].into_iter().map(SharedString::from));
                    if sink.has_transparency {
                        tags.push("A".into());
                    }
                    tags.extend(
                        sink.extra_channel_names
                            .iter()
                            .cloned()
                            .map(SharedString::from),
                    );
                }
            }
            NodeParams::ImageInput { source } => match ImageInputSource::parse(source) {
                ImageInputSource::Canvas { index, generation } => {
                    if let Some((_, obj)) = session
                        .document()
                        .iter_objects()
                        .find(|(oid, _)| oid.index() == index && oid.generation() == generation)
                        && let Some(Payload::Image(img)) =
                            session.document().payload_ref(obj.payload())
                        && let Some(bytes) = session.document().asset_bytes(img.asset)
                        && let Some(meta) = images.image_metadata(img.asset, &bytes)
                    {
                        push_image_metadata(&mut rows, &mut tags, meta);
                    }
                }
                ImageInputSource::Path(path) => {
                    if let Some(meta) = images.path_image_metadata(&path) {
                        push_image_metadata(&mut rows, &mut tags, meta);
                    }
                }
                ImageInputSource::Empty => {}
            },
            _ => {}
        },
        _ => {}
    }
    ObjectInfoDetails { rows, tags }
}

/// Live, user-visible name derived from payload content (title / filename / label).
/// `None` falls back to the stored object name.
fn payload_display_name(payload: Option<&Payload>) -> Option<String> {
    let raw: &str = match payload? {
        Payload::TodoList(p) => p.title.as_ref(),
        Payload::ColorPalette(p) => p.title.as_ref(),
        Payload::ScheduledTasks(p) => p.title.as_ref(),
        Payload::AsciiArtboard(p) => p.title.as_ref(),
        Payload::CodeBlock(p) => p.filename.as_ref(),
        Payload::Markdown(p) => p.filename.as_ref(),
        Payload::Bookmark(p) => p.label.as_ref(),
        Payload::CopyFiles(p) => p.label.as_ref(),
        _ => return None,
    };
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(super) fn placed_box(
    origin: Vec2,
    current: Vec2,
    screen_distance: f32,
    default_w: f32,
    default_h: f32,
    from_center: bool,
) -> (Vec2, f32, f32) {
    if screen_distance < CLICK_PX {
        return (
            Vec2::new(current.x - default_w * 0.5, current.y - default_h * 0.5),
            default_w,
            default_h,
        );
    }
    if from_center {
        let width = (2.0 * (current.x - origin.x).abs()).max(MIN_BOX_EXTENT);
        let height = (2.0 * (current.y - origin.y).abs()).max(MIN_BOX_EXTENT);
        return (
            Vec2::new(origin.x - width * 0.5, origin.y - height * 0.5),
            width,
            height,
        );
    }
    (
        Vec2::new(origin.x.min(current.x), origin.y.min(current.y)),
        (origin.x - current.x).abs().max(MIN_BOX_EXTENT),
        (origin.y - current.y).abs().max(MIN_BOX_EXTENT),
    )
}

pub(super) fn shape_draft_from_center(kind: DraftKind, from_center: bool) -> bool {
    from_center
        && matches!(
            kind,
            DraftKind::Rectangle | DraftKind::Ellipse | DraftKind::Polygon
        )
}

pub(super) fn has_placement_preview(tool: ToolKind) -> bool {
    matches!(
        tool,
        ToolKind::Bookmark
            | ToolKind::ColorPalette
            | ToolKind::Code
            | ToolKind::Markdown
            | ToolKind::TodoList
            | ToolKind::ScheduledTasks
            | ToolKind::AsciiArtboard
            | ToolKind::ComicGrid
            | ToolKind::CopyFiles
            | ToolKind::Node
    )
}

/// Creation tools that stay armed when Ctrl is held through commit, so the
/// next click/drag places another object instead of returning to Select.
pub(super) fn supports_ctrl_repeat_place(tool: ToolKind) -> bool {
    matches!(
        tool,
        ToolKind::Rectangle
            | ToolKind::Ellipse
            | ToolKind::Polygon
            | ToolKind::Text
            | ToolKind::Image
    )
}

pub(super) fn centered_placement_bounds(
    cursor: Vec2,
    world_size: Vec2,
    zoom: f32,
) -> Bounds<Pixels> {
    let width = world_size.x * zoom;
    let height = world_size.y * zoom;
    Bounds {
        origin: point(px(cursor.x - width * 0.5), px(cursor.y - height * 0.5)),
        size: size(px(width), px(height)),
    }
}

pub(super) fn object_placement_ghost_box(
    label: &str,
    icon: &str,
    screen_bounds: Bounds<Pixels>,
    zoom: f32,
    corner_radius: f32,
    theme: &Theme,
) -> gpui::Div {
    let z = zoom.clamp(0.45, 2.0);
    let icon_size = (15.0 * z).max(11.0);
    let label_size = (13.0 * z).max(9.0);
    let accent = to_hsla(theme.accent);
    let fill = to_hsla(Color {
        a: 0.10,
        ..theme.accent
    });
    let text = to_hsla(theme.text.primary);

    div()
        .absolute()
        .left(screen_bounds.origin.x)
        .top(screen_bounds.origin.y)
        .w(screen_bounds.size.width)
        .h(screen_bounds.size.height)
        .rounded(px((corner_radius * zoom).max(0.0)))
        .border_2()
        .border_dashed()
        .border_color(accent)
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .gap(px((6.0 * z).max(3.0)))
        .px(px(6.0 * z))
        .overflow_hidden()
        .font_family(UI_FONT_FAMILY)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(label_size))
        .text_color(text)
        .child(
            Icon::new(icon.to_owned())
                .size(px(icon_size))
                .color(theme.accent),
        )
        .child(div().whitespace_nowrap().child(label.to_owned()))
}

pub(super) fn object_placement_ghost(
    label: &str,
    icon: &str,
    screen_bounds: Bounds<Pixels>,
    zoom: f32,
    corner_radius: f32,
    theme: &Theme,
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .child(object_placement_ghost_box(
            label,
            icon,
            screen_bounds,
            zoom,
            corner_radius,
            theme,
        ))
        .into_any_element()
}

pub(super) fn draft_path(kind: DraftKind, sides: u32, width: f32, height: f32) -> VectorPath {
    match kind {
        DraftKind::Rectangle
        | DraftKind::Text
        | DraftKind::Code
        | DraftKind::Markdown
        | DraftKind::TodoList
        | DraftKind::ScheduledTasks
        | DraftKind::AsciiArtboard
        | DraftKind::ComicGrid
        | DraftKind::CopyFiles
        | DraftKind::Frame => VectorPath::rectangle(width, height, 0.0),
        DraftKind::Ellipse => VectorPath::ellipse(width, height),
        DraftKind::Polygon => VectorPath::polygon(sides, width, height),
    }
}

pub(super) fn has_pending_gesture(
    polygon_pending: &Option<PolygonPending>,
    drag: &Option<Drag>,
    session: &Session,
) -> bool {
    session.active_modal().is_some()
        || polygon_pending.is_some()
        || matches!(
            drag,
            Some(Drag::BoxDraft(_))
                | Some(Drag::Ink(_))
                | Some(Drag::InkErase)
                | Some(Drag::LineDraft(_))
                | Some(Drag::TodoTaskReorder(_))
                | Some(Drag::PaletteSwatchColor(_))
                | Some(Drag::PaletteSwatchReorder(_))
                | Some(Drag::ScheduledBar(_))
                | Some(Drag::ScheduledScrollbar(_))
                | Some(Drag::CopyFilesScroll(_))
                | Some(Drag::AsciiEdit(_))
                | Some(Drag::AsciiPan { .. })
                | Some(Drag::ComicKnife(_))
                | Some(Drag::ComicSeam(_))
                | Some(Drag::ComicContent(_))
                | Some(Drag::WireSocket(_))
        )
}

pub(super) fn cancel_pending_draft(
    polygon_pending: &mut Option<PolygonPending>,
    drag: &mut Option<Drag>,
    session: &mut Session,
) -> bool {
    if polygon_pending.take().is_some() {
        return true;
    }
    if session.active_modal().is_some() {
        let _ = session.modal_cancel();
        *drag = None;
        return true;
    }
    if matches!(
        drag,
        Some(Drag::BoxDraft(_))
            | Some(Drag::Point(_))
            | Some(Drag::PointTransform(_))
            | Some(Drag::Ink(_))
            | Some(Drag::InkErase)
            | Some(Drag::LineDraft(_))
            | Some(Drag::TodoTaskReorder(_))
            | Some(Drag::PaletteSwatchColor(_))
            | Some(Drag::PaletteSwatchReorder(_))
            | Some(Drag::ScheduledScrollbar(_))
            | Some(Drag::CopyFilesScroll(_))
            | Some(Drag::AsciiEdit(_))
            | Some(Drag::AsciiPan { .. })
            | Some(Drag::ComicKnife(_))
            | Some(Drag::WireSocket(_))
    ) {
        *drag = None;
        return true;
    }
    false
}

pub(super) fn apply_point(
    drag: &mut PointDrag,
    screen: Vec2,
    world: Vec2,
    transform: Transform2D,
    keys: GestureKeys,
) {
    let local = transform.unmap_point(world, drag.pivot);
    match drag.grab {
        Grab::Anchor => {
            let delta = anchor_delta(drag.start_local, local, keys.shift);
            for (point_ref, original) in &drag.originals {
                let Some(sp) = drag.path.geometry.subpath_mut(point_ref.contour) else {
                    continue;
                };
                if let Some(point) = sp.points.get_mut(point_ref.index) {
                    point.anchor.x = f64::from(original.x + delta.x);
                    point.anchor.y = f64::from(original.y + delta.y);
                }
            }
        }
        Grab::HandleIn | Grab::HandleOut => {
            let Some(sp) = drag.path.geometry.subpath_mut(drag.contour) else {
                return;
            };
            if drag.index >= sp.points.len() {
                return;
            }
            let mut pt = PathPoint::from(sp.points[drag.index]);
            let tip = if keys.shift {
                snap_axis(pt.anchor, local)
            } else {
                local
            };
            match handle_offset(pt.anchor, tip) {
                Some(handle) => {
                    set_draft_handle(
                        &mut pt,
                        handle,
                        matches!(drag.grab, Grab::HandleIn),
                        !keys.alt,
                    );
                }
                None => {
                    if matches!(drag.grab, Grab::HandleIn) {
                        pt.handle_in = None;
                    } else {
                        pt.handle_out = None;
                    }
                }
            }
            sp.points[drag.index] = duckx_core::PathAnchor::from(pt);
        }
        Grab::InsertedHandle { ref mut pulled } => {
            let dist = (screen.x - drag.start_screen.x).hypot(screen.y - drag.start_screen.y);
            if pulled.is_none() && dist < CLICK_PX {
                return;
            }
            let Some(sp) = drag.path.geometry.subpath_mut(drag.contour) else {
                return;
            };
            if drag.index >= sp.points.len() {
                return;
            }
            let mut pt = PathPoint::from(sp.points[drag.index]);
            if pulled.is_none() {
                let len = sp.points.len();
                let prev_idx = drag.index.checked_sub(1).unwrap_or(len - 1);
                let next_idx = (drag.index + 1) % len;
                let prev = sp.points[prev_idx].anchor;
                let next = sp.points[next_idx].anchor;
                let tangent_x = (next.x - prev.x) as f32;
                let tangent_y = (next.y - prev.y) as f32;
                let dx = local.x - pt.anchor.x;
                let dy = local.y - pt.anchor.y;
                let inbound = (dx * tangent_x + dy * tangent_y) < 0.0;
                *pulled = Some(inbound);
            }
            let inbound = pulled.unwrap_or(false);
            if dist < CLICK_PX {
                if !keys.alt {
                    pt.handle_in = None;
                    pt.handle_out = None;
                } else if inbound {
                    pt.handle_in = None;
                } else {
                    pt.handle_out = None;
                }
            } else {
                let tip = if keys.shift {
                    snap_axis(pt.anchor, local)
                } else {
                    local
                };
                match handle_offset(pt.anchor, tip) {
                    Some(handle) => set_draft_handle(&mut pt, handle, inbound, !keys.alt),
                    None => {
                        if !keys.alt {
                            pt.handle_in = None;
                            pt.handle_out = None;
                        } else if inbound {
                            pt.handle_in = None;
                        } else {
                            pt.handle_out = None;
                        }
                    }
                }
            }
            sp.points[drag.index] = duckx_core::PathAnchor::from(pt);
        }
    }
}

pub(super) fn handle_offset(anchor: Vec2, local: Vec2) -> Option<Vec2> {
    let offset = Vec2::new(local.x - anchor.x, local.y - anchor.y);
    if offset.x.abs() < 1e-3 && offset.y.abs() < 1e-3 {
        None
    } else {
        Some(offset)
    }
}

pub(super) fn drag_corner(origin: Vec2, current: Vec2, constrain: bool) -> Vec2 {
    if !constrain {
        return current;
    }
    let dx = current.x - origin.x;
    let dy = current.y - origin.y;
    let side = dx.abs().max(dy.abs());
    Vec2::new(
        origin.x + if dx < 0.0 { -side } else { side },
        origin.y + if dy < 0.0 { -side } else { side },
    )
}

pub(super) fn set_draft_handle(point: &mut PathPoint, handle: Vec2, inbound: bool, mirror: bool) {
    let opposite = Vec2::new(-handle.x, -handle.y);
    if inbound {
        point.handle_in = Some(handle);
        if mirror {
            point.handle_out = Some(opposite);
        }
    } else {
        point.handle_out = Some(handle);
        if mirror {
            point.handle_in = Some(opposite);
        }
    }
}

pub(super) fn near_screen(at: Vec2, screen: Vec2, radius: f32) -> bool {
    (at.x - screen.x).hypot(at.y - screen.y) <= radius
}

pub(super) fn screen_point(at: Vec2) -> Point<Pixels> {
    point(px(at.x), px(at.y))
}

pub(super) fn hit_draft_handle(
    points: &[PathPoint],
    screen: Vec2,
    to_screen: impl Fn(Vec2) -> Vec2,
) -> Option<(usize, bool)> {
    for (index, point) in points.iter().enumerate() {
        for (inbound, handle) in [(false, point.handle_out), (true, point.handle_in)] {
            let Some(handle) = handle else {
                continue;
            };
            let tip = to_screen(Vec2::new(
                point.anchor.x + handle.x,
                point.anchor.y + handle.y,
            ));
            if near_screen(tip, screen, HANDLE_HIT) {
                return Some((index, inbound));
            }
        }
    }
    None
}

pub(super) fn hit_draft_anchor(
    points: &[PathPoint],
    screen: Vec2,
    to_screen: impl Fn(Vec2) -> Vec2,
) -> Option<usize> {
    points.iter().enumerate().find_map(|(index, point)| {
        near_screen(to_screen(point.anchor), screen, ANCHOR_HIT).then_some(index)
    })
}

pub(super) fn snap_axis(origin: Vec2, point: Vec2) -> Vec2 {
    let dx = point.x - origin.x;
    let dy = point.y - origin.y;
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return point;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    Vec2::new(
        origin.x + snapped.cos() * len,
        origin.y + snapped.sin() * len,
    )
}

pub(super) fn world_point_to_local(
    point: PathPoint,
    transform: Transform2D,
    pivot: Vec2,
) -> PathPoint {
    let anchor = transform.unmap_point(point.anchor, pivot);
    let local_offset = |offset: Option<Vec2>| {
        offset.map(|offset| {
            let tip = transform.unmap_point(
                Vec2::new(point.anchor.x + offset.x, point.anchor.y + offset.y),
                pivot,
            );
            Vec2::new(tip.x - anchor.x, tip.y - anchor.y)
        })
    };
    PathPoint {
        anchor,
        handle_in: local_offset(point.handle_in),
        handle_out: local_offset(point.handle_out),
    }
}

pub(super) fn px_vec(point: Point<Pixels>) -> Vec2 {
    Vec2::new(point.x.as_f32(), point.y.as_f32())
}

pub(super) fn cubic_at(p0: Vec2, c1: Vec2, c2: Vec2, p1: Vec2, t: f32) -> Vec2 {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    Vec2::new(
        uu * u * p0.x + 3.0 * uu * t * c1.x + 3.0 * u * tt * c2.x + tt * t * p1.x,
        uu * u * p0.y + 3.0 * uu * t * c1.y + 3.0 * u * tt * c2.y + tt * t * p1.y,
    )
}

pub(super) fn hit_outline_anchor(
    outline: &CanvasOutline,
    contour: usize,
    screen: Vec2,
    radius: f32,
) -> Option<usize> {
    let points = &outline.contours.get(contour)?.points;
    let mut best: Option<(usize, f32)> = None;
    for (index, point) in points.iter().enumerate() {
        let at = px_vec(point.anchor);
        let dist = (at.x - screen.x).hypot(at.y - screen.y);
        if dist <= radius && best.is_none_or(|(_, best_dist)| dist < best_dist) {
            best = Some((index, dist));
        }
    }
    best.map(|(index, _)| index)
}

pub(super) fn hit_outline_handle(
    outline: &CanvasOutline,
    contour: usize,
    screen: Vec2,
) -> Option<(usize, bool)> {
    let points = &outline.contours.get(contour)?.points;
    let mut best: Option<(usize, bool, f32)> = None;
    for (index, point) in points.iter().enumerate() {
        for (inbound, at) in [(true, point.handle_in), (false, point.handle_out)] {
            let Some(at) = at else {
                continue;
            };
            let dist = (at.x.as_f32() - screen.x).hypot(at.y.as_f32() - screen.y);
            if dist <= HANDLE_HIT && best.is_none_or(|(_, _, best_dist)| dist < best_dist) {
                best = Some((index, inbound, dist));
            }
        }
    }
    best.map(|(index, inbound, _)| (index, inbound))
}

pub(super) fn edit_point_selection(
    selected: &mut Vec<PathPointRef>,
    point: PathPointRef,
    extend: bool,
) {
    if extend {
        if let Some(pos) = selected.iter().position(|item| *item == point) {
            selected.remove(pos);
        } else {
            selected.push(point);
        }
        return;
    }
    if !selected.contains(&point) {
        selected.clear();
        selected.push(point);
    }
}

/// Every outline anchor inside the rubber-band rect, across all contours.
pub(super) fn point_marquee_hits(
    outline: &CanvasOutline,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
) -> Vec<PathPointRef> {
    let mut hits = Vec::new();
    for (contour, contour_outline) in outline.contours.iter().enumerate() {
        for (index, point) in contour_outline.points.iter().enumerate() {
            let at = px_vec(point.anchor);
            if at.x >= left && at.x <= right && at.y >= top && at.y <= bottom {
                hits.push(PathPointRef { contour, index });
            }
        }
    }
    hits
}

pub(super) fn indexes_on_contour(points: &[PathPointRef], contour: usize) -> Vec<usize> {
    points
        .iter()
        .filter(|point| point.contour == contour)
        .map(|point| point.index)
        .collect()
}

pub(super) fn anchor_delta(start: Vec2, current: Vec2, shift: bool) -> Vec2 {
    let delta = Vec2::new(current.x - start.x, current.y - start.y);
    if !shift {
        return delta;
    }
    if delta.x.abs() >= delta.y.abs() {
        Vec2::new(delta.x, 0.0)
    } else {
        Vec2::new(0.0, delta.y)
    }
}

pub(super) fn hit_outline_segment(
    outline: &CanvasOutline,
    contour: usize,
    screen: Vec2,
) -> Option<(usize, f32)> {
    let c = outline.contours.get(contour)?;
    let count = c.points.len();
    if count < 2 {
        return None;
    }
    let segments = if c.closed { count } else { count - 1 };
    let mut best: Option<(usize, f32, f32)> = None;
    for index in 0..segments {
        let current = &c.points[index];
        let next = &c.points[(index + 1) % count];
        let p0 = px_vec(current.anchor);
        let p1 = px_vec(next.anchor);
        let straight = current.handle_out.is_none() && next.handle_in.is_none();
        let samples = if straight { 1 } else { 32 };
        let c1 = current.handle_out.map(px_vec).unwrap_or(p0);
        let c2 = next.handle_in.map(px_vec).unwrap_or(p1);
        let mut prev = p0;
        for sample in 1..=samples {
            let sample_t = sample as f32 / samples as f32;
            let at = if straight {
                p1
            } else {
                cubic_at(p0, c1, c2, p1, sample_t)
            };
            let (dist, local_t) = segment_distance(screen, prev, at);
            if dist <= 10.0 && best.is_none_or(|(_, _, best_dist)| dist < best_dist) {
                let t = (((sample - 1) as f32 + local_t) / samples as f32).clamp(0.02, 0.98);
                best = Some((index, t, dist));
            }
            prev = at;
        }
    }
    best.map(|(index, t, _)| (index, t))
}

pub(super) fn corner_drag_radius(
    path: &VectorPath,
    contour: usize,
    index: usize,
    distance: f32,
) -> f32 {
    let points = path.contour_points(contour);
    let closed = path.contour_closed(contour);
    let len = points.len();
    if len < 3 || index >= len {
        return 0.0;
    }
    let prev = if index > 0 {
        Some(index - 1)
    } else {
        closed.then_some(len - 1)
    };
    let next = if index + 1 < len {
        Some(index + 1)
    } else {
        closed.then_some(0)
    };
    let Some((prev, next)) = prev.zip(next) else {
        return 0.0;
    };
    let prev_pt = points[prev];
    let curr_pt = points[index];
    let next_pt = points[next];
    let corner = curr_pt.anchor;

    let incoming_vec =
        |anchor: Vec2, handle: Option<Vec2>, far_anchor: Vec2, far_handle: Option<Vec2>| -> Vec2 {
            if let Some(h) = handle
                && h.x.hypot(h.y) > 0.5
            {
                return h;
            }
            if let Some(fh) = far_handle {
                let v = Vec2::new(
                    far_anchor.x + fh.x - anchor.x,
                    far_anchor.y + fh.y - anchor.y,
                );
                if v.x.hypot(v.y) > 0.5 {
                    return v;
                }
            }
            Vec2::new(far_anchor.x - anchor.x, far_anchor.y - anchor.y)
        };

    let u = incoming_vec(
        corner,
        curr_pt.handle_in,
        prev_pt.anchor,
        prev_pt.handle_out,
    );
    let v = incoming_vec(
        corner,
        curr_pt.handle_out,
        next_pt.anchor,
        next_pt.handle_in,
    );
    let u_len = u.x.hypot(u.y);
    let v_len = v.x.hypot(v.y);
    if u_len <= 0.5 || v_len <= 0.5 {
        return 0.0;
    }
    let dot = ((u.x / u_len) * (v.x / v_len) + (u.y / u_len) * (v.y / v_len)).clamp(-0.999, 0.999);
    let angle = dot.acos();
    if angle <= 0.08 || angle >= std::f32::consts::PI - 0.08 {
        return 0.0;
    }
    distance.max(0.0) * (angle * 0.5).tan()
}

pub(crate) fn reveal_stroke(stroke: &mut Rgba, stroke_width: &mut f32) {
    if stroke.a <= 0.001 {
        *stroke = DEFAULT_STROKE;
    }
    if *stroke_width <= 0.001 {
        *stroke_width = 2.0;
    }
}

pub(super) fn segment_distance(point: Vec2, start: Vec2, end: Vec2) -> (f32, f32) {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let span = dx * dx + dy * dy;
    let t = if span < 1e-6 {
        0.0
    } else {
        (((point.x - start.x) * dx) + ((point.y - start.y) * dy)) / span
    };
    let t = t.clamp(0.0, 1.0);
    let nearest = Vec2::new(start.x + dx * t, start.y + dy * t);
    ((point.x - nearest.x).hypot(point.y - nearest.y), t)
}

pub(super) fn placed_outline_shape(
    id: &str,
    transform: Transform2D,
    path: &VectorPath,
    pivot: Vec2,
    viewport: duckx_core::Viewport,
) -> CanvasShape {
    let outline = resolved_path_outline(viewport, transform, path, pivot);
    let zoom = viewport.zoom();
    let screen_w = (pivot.x * transform.scale.x).abs() * zoom;
    let screen_h = (pivot.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + pivot.x * 0.5,
        transform.translation.y + pivot.y * 0.5,
    ));
    CanvasShape {
        id: id.into(),
        origin: point(px(center.x - screen_w * 0.5), px(center.y - screen_h * 0.5)),
        size: size(px(screen_w), px(screen_h)),
        rotation_degrees: transform.rotation.to_degrees(),
        corner_radius: px(0.0),
        fill: Color::TRANSPARENT,
        stroke: Color::TRANSPARENT,
        stroke_width: px(0.0),
        stroke_dashed: false,
        dash_length: px(0.0),
        dash_gap: px(0.0),
        image: None,
        image_frame_index: 0,
        image_edge_pad: 0,
        opacity: 1.0,
        label: None,
        outline: Some(outline),
        strokes: Vec::new(),
        line: None,
        hit_mask: None,
        document: None,
        todo: None,
        color_palette: None,
        scheduled_tasks: None,
        ascii_artboard: None,
        comic_grid: None,
        copy_files: None,
        shadow: false,
        flow: None,
        clip_masks: Vec::new(),
        loading: None,
    }
}

pub(super) fn styled_path_shape(
    id: &str,
    transform: Transform2D,
    path: &VectorPath,
    pivot: Vec2,
    viewport: duckx_core::Viewport,
    fallback_fill: Color,
) -> CanvasShape {
    let zoom = viewport.zoom();
    let mut shape = placed_outline_shape(id, transform, path, pivot, viewport);
    shape.fill = path
        .fill
        .as_ref()
        .map(|p| ui_color(p.representative_rgba()))
        .unwrap_or(fallback_fill);
    shape.stroke = ui_color(path.stroke.representative_rgba());
    shape.stroke_width = px((path.stroke_width * zoom).max(0.0));
    shape.stroke_dashed = path.border_dashed;
    shape.dash_length = px((path.border_dash_length * zoom).max(0.0));
    shape.dash_gap = px((path.border_dash_gap * zoom).max(0.0));
    if let Some(outline) = shape.outline.as_mut() {
        attach_path_stroke_outline(
            outline,
            viewport,
            transform,
            path,
            shape.fill.a,
            pivot,
            None,
        );
    }
    shape
}

pub(super) fn outline_shape(
    id: &str,
    transform: Transform2D,
    path: &VectorPath,
    pivot: Vec2,
    viewport: duckx_core::Viewport,
    fill: Color,
    dashed: bool,
) -> CanvasShape {
    let mut shape = placed_outline_shape(id, transform, path, pivot, viewport);
    shape.fill = if dashed { Color::TRANSPARENT } else { fill };
    shape.stroke = fill;
    shape.stroke_width = px(1.5);
    shape.stroke_dashed = dashed;
    shape.dash_length = px(6.0);
    shape.dash_gap = px(4.0);
    shape
}

pub(super) fn handle_knob(
    at: Point<Pixels>,
    anchor: bool,
    selected: bool,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let handle = if anchor {
        CanvasHandle::anchor(selected)
    } else {
        CanvasHandle::circle().selected(false).size(px(8.0))
    };
    div()
        .absolute()
        .left(at.x - px(8.0))
        .top(at.y - px(8.0))
        .w(px(16.0))
        .h(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .child(handle.theme(theme.clone()).density(density))
}

/// Concentric Nested-Curves anchor marker for the active Key Point in multi-point alignment.
pub(super) fn key_point_knob(at: Point<Pixels>, theme: &Theme) -> impl IntoElement {
    let accent = to_hsla(theme.handle.handle_color);
    let contrast = to_hsla(theme.handle.handle_border);
    let core_radius = (theme.frame.radius_min - 1.0).max(1.0);
    let ring = |size: f32, radius: f32, bg| {
        div()
            .w(px(size))
            .h(px(size))
            .rounded(px(radius))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
    };

    ring(18.0, core_radius + 5.0, contrast)
        .absolute()
        .left(at.x - px(9.0))
        .top(at.y - px(9.0))
        .cursor_pointer()
        .child(
            ring(16.0, core_radius + 4.0, accent).child(
                ring(12.0, core_radius + 2.0, contrast).child(ring(8.0, core_radius, accent)),
            ),
        )
}

pub(super) fn screen_bounds(anchor: Vec2, current: Vec2) -> Bounds<Pixels> {
    Bounds {
        origin: Point {
            x: px(anchor.x.min(current.x)),
            y: px(anchor.y.min(current.y)),
        },
        size: Size {
            width: px((anchor.x - current.x).abs()),
            height: px((anchor.y - current.y).abs()),
        },
    }
}

pub(crate) fn ui_color(color: Rgba) -> Color {
    Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

pub(crate) fn core_rgba(color: Color) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

pub(super) fn fit_edge(width: f32, height: f32, max_edge: f32) -> (f32, f32) {
    let width = width.max(1.0);
    let height = height.max(1.0);
    let scale = (max_edge / width.max(height)).min(1.0);
    (width * scale, height * scale)
}

pub(crate) fn read_image(path: &PathBuf) -> Option<(Vec<u8>, f32, f32)> {
    let bytes = std::fs::read(path).ok()?;
    let (width, height) = duckx_render::image_dimensions_from_bytes(&bytes)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((bytes, width as f32, height as f32))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use duckx_core::{NodeKind, NodePayload};
    use duckx_render::{DecodedImage, ExtraChannel, encode_exr, encode_tiff};

    fn row_value<'a>(info: &'a ObjectInfoDetails, label: &str) -> Option<&'a str> {
        info.rows
            .iter()
            .find(|(k, _)| k.as_ref() == label)
            .map(|(_, v)| v.as_ref())
    }

    fn tag_strs(info: &ObjectInfoDetails) -> Vec<&str> {
        info.tags.iter().map(SharedString::as_ref).collect()
    }

    fn encode_png_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(w, h))
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("png");
        out.into_inner()
    }

    fn encode_jpeg_rgb(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(w, h))
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .expect("jpeg");
        out.into_inner()
    }

    #[test]
    fn object_info_details_reports_format_and_channels_for_images() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let mut images = ImageGallery::new();
        let sinks = HashMap::new();

        // RGBA PNG
        let png = encode_png_rgba(4, 3);
        let res = session.exec(AddObject {
            name: "Banner".into(),
            object: NewObject::Image {
                width: 4.0,
                height: 3.0,
                bytes: png,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        });
        let png_id = match res {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        session.select_only(png_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("PNG · 8-bit"));
        assert_eq!(row_value(&info, "Size"), Some("4 × 3"));
        assert_eq!(row_value(&info, "Channels"), Some("4 ch (RGBA)"));
        assert_eq!(tag_strs(&info), vec!["R", "G", "B", "A"]);

        // JPEG
        let jpg = encode_jpeg_rgb(5, 2);
        let jpg_id = match session.exec(AddObject {
            name: "Photo".into(),
            object: NewObject::Image {
                width: 5.0,
                height: 2.0,
                bytes: jpg,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        session.select_only(jpg_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("JPEG · 8-bit"));
        assert_eq!(row_value(&info, "Size"), Some("5 × 2"));
        assert_eq!(row_value(&info, "Channels"), Some("3 ch (RGB)"));
        assert_eq!(tag_strs(&info), vec!["R", "G", "B"]);

        // Multi-channel TIFF (opaque RGB + 2 custom)
        let mc_img = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([10, 20, 30, 255].repeat(4)),
            extra_channels: vec![
                ExtraChannel {
                    name: "Roughness".into(),
                    data: Arc::from([100u8; 4]),
                },
                ExtraChannel {
                    name: "Metallic".into(),
                    data: Arc::from([200u8; 4]),
                },
            ],
        };
        let tiff = encode_tiff(&mc_img).expect("tiff");
        let tiff_id = match session.exec(AddObject {
            name: "Packed".into(),
            object: NewObject::Image {
                width: 2.0,
                height: 2.0,
                bytes: tiff,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        session.select_only(tiff_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("TIFF · 8-bit"));
        assert_eq!(row_value(&info, "Size"), Some("2 × 2"));
        assert_eq!(row_value(&info, "Channels"), Some("5 ch (RGB + 2)"));
        assert_eq!(
            tag_strs(&info),
            vec!["R", "G", "B", "Roughness", "Metallic"]
        );

        // Multi-channel EXR (RGBA + 2 custom)
        let exr = encode_exr(&mc_img).expect("exr");
        let exr_id = match session.exec(AddObject {
            name: "HdrPacked".into(),
            object: NewObject::Image {
                width: 2.0,
                height: 2.0,
                bytes: exr,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        session.select_only(exr_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("EXR · 16-bit float"));
        assert_eq!(row_value(&info, "Size"), Some("2 × 2"));
        assert_eq!(row_value(&info, "Channels"), Some("6 ch (RGBA + 2)"));
        assert_eq!(
            tag_strs(&info),
            vec!["R", "G", "B", "A", "Roughness", "Metallic"]
        );

        // Image Input node pointing to canvas TIFF
        let mut input_node = NodePayload::new(NodeKind::ImageInput);
        input_node.params = NodeParams::ImageInput {
            source: ImageInputSource::format_canvas(tiff_id.index(), tiff_id.generation()),
        };
        let input_id = match session.exec(AddObject {
            name: "Input".into(),
            object: NewObject::Node(input_node),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        session.select_only(input_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("TIFF · 8-bit"));
        assert_eq!(row_value(&info, "Channels"), Some("5 ch (RGB + 2)"));
        assert_eq!(
            tag_strs(&info),
            vec!["R", "G", "B", "Roughness", "Metallic"]
        );
    }

    #[test]
    fn object_info_details_reports_output_image_sink_channels() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let mut images = ImageGallery::new();
        let mut sinks = HashMap::new();

        let out_node = NodePayload::new(NodeKind::ImageOutput);
        let out_id = match session.exec(AddObject {
            name: "Output Image".into(),
            object: NewObject::Node(out_node),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        let mut sink = super::nodes::SinkRuntimeState::default();
        sink.preview_dims = Some((512, 512));
        sink.full_dims = Some((4096, 4096));
        sink.has_transparency = true;
        sink.extra_channel_names = vec!["Roughness".into(), "AO".into()];
        sinks.insert(out_id, sink);

        session.select_only(out_id);
        let info = object_info_details(&session, &mut images, None, &sinks);
        assert_eq!(row_value(&info, "Format"), Some("PNG"));
        assert_eq!(row_value(&info, "Size"), Some("4096 × 4096"));
        assert_eq!(row_value(&info, "Channels"), Some("6 ch (RGBA + 2)"));
        assert_eq!(tag_strs(&info), vec!["R", "G", "B", "A", "Roughness", "AO"]);
    }
}
