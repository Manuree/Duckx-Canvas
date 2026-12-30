//! Viewport focus (`F`), Quick Look (`Space`), and asset-panel focus cycling.
//!
//! `F` zoom-fits the current selection to 80% of the screen. A following `F`
//! with nothing selected zooms back out to 20%, matching the previous app.
//! Space toggles a full-window preview of the single selected image. Asset
//! rows that share one image cycle through each placement.

use std::sync::Arc;

use duckx_core::{AssetId, ObjectId, Payload, Session};
use gpui::{
    AnyElement, Context, IntoElement, ObjectFit, ParentElement, RenderImage, SharedString, Styled,
    Window, div, px,
};
use gpui_duckx::{AssetEntry, ClampedImage, FrameTier, ModalBackdrop, SnackbarKind, Theme};

use super::Editor;

/// Fraction of the screen a focused selection should occupy.
const FOCUS_FILL_RATIO: f32 = 0.8;
/// Zoom restored by `F` when nothing is selected after a focus.
const UNFOCUS_ZOOM: f32 = 0.2;
/// Quick Look inset in large-frame padding steps (8px × 6 = 48px at the default rules).
const QUICK_LOOK_INSET_STEPS: f32 = 6.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AssetPanelFocus {
    key: AssetRowKey,
    object_ids: Vec<ObjectId>,
    current_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssetRowKey {
    Image(AssetId),
    Object(ObjectId),
}

impl AssetRowKey {
    fn parse(key: &str) -> Option<Self> {
        if let Some(hex) = key.strip_prefix("asset:") {
            return Some(Self::Image(parse_asset_id(hex)?));
        }
        super::parse_object_key(key).map(Self::Object)
    }
}

fn asset_row_key(asset: AssetId) -> SharedString {
    format!("asset:{asset}").into()
}

fn parse_asset_id(hex: &str) -> Option<AssetId> {
    if hex.len() != AssetId::LEN * 2 {
        return None;
    }
    let mut bytes = [0u8; AssetId::LEN];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(AssetId::from_digest(bytes))
}

pub(super) fn asset_entries(session: &Session) -> Vec<AssetEntry> {
    let mut rows = Vec::new();
    let mut seen_assets = std::collections::HashSet::new();
    for (id, object) in session.document().iter_objects() {
        let Some(payload) = session.document().payload(object.payload()) else {
            continue;
        };
        match payload {
            Payload::Image(image) => {
                if !seen_assets.insert(image.asset) {
                    continue;
                }
                let label = object.name().trim();
                let label = if label.is_empty() { "Image" } else { label };
                rows.push(AssetEntry::new(asset_row_key(image.asset), label).icon("photo"));
            }
            Payload::AnimatedImage(anim) => {
                if !seen_assets.insert(anim.asset) {
                    continue;
                }
                let label = object.name().trim();
                let label = if label.is_empty() { "Animation" } else { label };
                rows.push(AssetEntry::new(asset_row_key(anim.asset), label).icon("gif"));
            }
            Payload::Svg(svg) => {
                if !seen_assets.insert(svg.asset) {
                    continue;
                }
                let label = object.name().trim();
                let label = if label.is_empty() { "SVG" } else { label };
                rows.push(AssetEntry::new(asset_row_key(svg.asset), label).icon("vector"));
            }
            Payload::CodeBlock(code) => {
                rows.push(
                    AssetEntry::new(
                        super::object_key(id),
                        asset_label(code.filename.as_ref(), object.name()),
                    )
                    .icon("code"),
                );
            }
            Payload::Markdown(md) => {
                rows.push(
                    AssetEntry::new(
                        super::object_key(id),
                        asset_label(md.filename.as_ref(), object.name()),
                    )
                    .icon("markdown"),
                );
            }
            _ => {}
        }
    }
    rows.sort_by(|a, b| {
        a.label()
            .to_ascii_lowercase()
            .cmp(&b.label().to_ascii_lowercase())
            .then_with(|| a.id().as_ref().cmp(b.id().as_ref()))
    });
    rows
}

fn asset_label(name: &str, fallback: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        fallback.to_string()
    } else {
        name.to_string()
    }
}

pub(super) fn selected_asset_entry_id(session: &Session) -> Option<SharedString> {
    let id = session.selection().active()?;
    match session.document().object_payload(id)? {
        Payload::Image(image) => Some(asset_row_key(image.asset)),
        Payload::AnimatedImage(anim) => Some(asset_row_key(anim.asset)),
        Payload::Svg(svg) => Some(asset_row_key(svg.asset)),
        Payload::CodeBlock(_) | Payload::Markdown(_) => Some(super::object_key(id)),
        _ => None,
    }
}

fn object_ids_for_row(session: &Session, key: &AssetRowKey) -> Vec<ObjectId> {
    match key {
        AssetRowKey::Image(asset) => session
            .document()
            .iter_objects()
            .filter_map(
                |(id, object)| match session.document().payload(object.payload())? {
                    Payload::Image(image) => (image.asset == *asset).then_some(id),
                    Payload::AnimatedImage(anim) => (anim.asset == *asset).then_some(id),
                    Payload::Svg(svg) => (svg.asset == *asset).then_some(id),
                    _ => None,
                },
            )
            .collect(),
        AssetRowKey::Object(id) => session
            .document()
            .object(*id)
            .map(|_| vec![*id])
            .unwrap_or_default(),
    }
}

fn advance_asset_focus(
    state: &mut Option<AssetPanelFocus>,
    key: AssetRowKey,
    object_ids: Vec<ObjectId>,
) -> Option<ObjectId> {
    if object_ids.is_empty() {
        *state = None;
        return None;
    }
    let current_index = match state.as_mut() {
        Some(existing) if existing.key == key => {
            existing.object_ids = object_ids;
            existing.current_index = (existing.current_index + 1) % existing.object_ids.len();
            existing.current_index
        }
        _ => {
            *state = Some(AssetPanelFocus {
                key,
                object_ids,
                current_index: 0,
            });
            0
        }
    };
    state
        .as_ref()
        .and_then(|focus| focus.object_ids.get(current_index).copied())
}

impl Editor {
    pub(super) fn handle_focus_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.custom_svg.search_focus.is_focused(window)
            || self.custom_svg.is_name_input_focused(window)
            || self.custom_png.search_focus.is_focused(window)
            || self.emoji.search_focus.is_focused(window)
            || self.group_layers.rename_focus.is_focused(window)
            || self.ai_nodes.any_prompt_input_focused(window, cx)
        {
            return false;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let chord = !mods.control && !mods.platform && !mods.alt && !mods.function;
        if self.quick_look.is_some()
            && chord
            && !mods.shift
            && (key.eq_ignore_ascii_case("space") || key.eq_ignore_ascii_case("escape"))
        {
            self.quick_look = None;
            cx.notify();
            return true;
        }
        if !chord || self.focus_keys_blocked() {
            return false;
        }
        if key.eq_ignore_ascii_case("f") {
            self.focus_selection(cx);
            return true;
        }
        if key.eq_ignore_ascii_case("space") && !mods.shift && self.toggle_quick_look() {
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn focus_keys_blocked(&self) -> bool {
        self.inline_edit.target.is_some()
            || self.group_layers.rename_target.is_some()
            || self.crop.is_open()
            || self.chrome.settings_open
            || self.chrome.new_doc_modal_open
            || self.chrome.open_doc_modal_open
            || self.custom_svg.is_modal_open()
            || self.frame_sync.has_pending_append()
            || self.package_recovery.open
            || self.doc_io.file_op.is_some()
            || self.session.active_modal().is_some()
            || self.ascii.image_modal.is_some()
            || self.ascii.stamps_modal_open
            || self.ascii.text_popover_open
            || self.place_search.is_open()
            || self
                .copy_files
                .modal
                .as_ref()
                .is_some_and(|modal| !modal.headless)
    }

    fn focus_selection(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        if ids.is_empty() {
            if self.viewport_focus_restore {
                self.animate_camera_to(None, Some(UNFOCUS_ZOOM), cx);
                self.viewport_focus_restore = false;
            } else {
                self.show_toast(SnackbarKind::Info, "Nothing to focus", cx);
            }
            cx.notify();
            return;
        }
        if self.animate_fit_objects(&ids, cx) {
            self.viewport_focus_restore = true;
            self.quick_look = None;
        } else {
            self.show_toast(SnackbarKind::Info, "Nothing to focus", cx);
        }
        cx.notify();
    }

    pub(crate) fn animate_fit_objects(&mut self, ids: &[ObjectId], cx: &mut Context<Self>) -> bool {
        let Some(bounds) = union_world_bounds(&self.session, ids) else {
            return false;
        };
        self.animate_camera_fit_bounds(bounds, FOCUS_FILL_RATIO, cx)
    }

    #[allow(dead_code)]
    pub(crate) fn fit_objects(&mut self, ids: &[ObjectId]) -> bool {
        let Some(bounds) = union_world_bounds(&self.session, ids) else {
            return false;
        };
        self.session
            .context_mut()
            .viewport_mut()
            .fit_bounds(bounds, FOCUS_FILL_RATIO)
    }

    pub(super) fn focus_asset_entry(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = AssetRowKey::parse(key) else {
            cx.notify();
            return;
        };
        let object_ids = object_ids_for_row(&self.session, &row);
        let Some(object_id) = advance_asset_focus(&mut self.asset_focus, row, object_ids) else {
            cx.notify();
            return;
        };
        self.session.select_only(object_id);
        if self.animate_fit_objects(&[object_id], cx) {
            self.viewport_focus_restore = true;
        }
        self.quick_look = None;
        self.set_tool("select", window, cx);
        self.focus.focus(window, cx);
    }

    fn toggle_quick_look(&mut self) -> bool {
        if self.quick_look.is_some() {
            self.quick_look = None;
            return true;
        }
        let Some(id) = self.single_selected_image() else {
            return false;
        };
        self.quick_look = Some(id);
        true
    }

    fn single_selected_image(&self) -> Option<ObjectId> {
        if self.session.selection().len() != 1 {
            return None;
        }
        let id = self.session.selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::Image(_) | Payload::AnimatedImage(_))
        )
        .then_some(id)
    }

    pub(super) fn quick_look_asset(&self) -> Option<AssetId> {
        let id = self.quick_look?;
        match self.session.document().object_payload(id)? {
            Payload::Image(image) => Some(image.asset),
            Payload::AnimatedImage(anim) => Some(anim.asset),
            _ => None,
        }
    }

    pub(super) fn quick_look_overlay(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ql_id = self.quick_look?;
        let payload = self.session.document().object_payload(ql_id)?;
        let (image, frame_index) = match payload {
            Payload::Image(img) => (self.images.frame(window, img.asset, 0.0), 0usize),
            Payload::AnimatedImage(anim) => {
                let image = self.animated.gallery.render_image(anim.asset);
                let frame = self
                    .animated
                    .gallery
                    .active_frame_index(ql_id, anim.asset, anim.current_frame);
                (image, frame)
            }
            _ => return None,
        };
        let inset = px(theme.frame.padding(FrameTier::Large) * QUICK_LOOK_INSET_STEPS);
        let view = cx.entity();
        let mut layer = ModalBackdrop::new("quick-look-backdrop")
            .on_dismiss(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.quick_look = None;
                    cx.notify();
                });
            })
            .theme(theme.clone());
        if let Some(image) = image {
            layer = layer.child(
                div()
                    .size_full()
                    .p(inset)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(quick_look_image(image, frame_index)),
            );
        }
        Some(layer.into_any_element())
    }
}

fn quick_look_image(image: Arc<RenderImage>, frame_index: usize) -> impl IntoElement {
    let edge_pad = crate::images::gpu_image_edge_pad(&image);
    ClampedImage::new(image)
        .frame_index(frame_index)
        .edge_pad(edge_pad)
        .object_fit(ObjectFit::Contain)
}

fn union_world_bounds(session: &Session, ids: &[ObjectId]) -> Option<duckx_core::Aabb> {
    let mut union: Option<duckx_core::Aabb> = None;
    for id in ids {
        let Some(bounds) = session.document().world_aabb(*id) else {
            continue;
        };
        if !bounds.width().is_finite()
            || !bounds.height().is_finite()
            || bounds.width() <= 0.0
            || bounds.height() <= 0.0
        {
            continue;
        }
        union = Some(match union {
            None => bounds,
            Some(existing) => duckx_core::Aabb {
                min: duckx_core::Vec2::new(
                    existing.min.x.min(bounds.min.x),
                    existing.min.y.min(bounds.min.y),
                ),
                max: duckx_core::Vec2::new(
                    existing.max.x.max(bounds.max.x),
                    existing.max.y.max(bounds.max.y),
                ),
            },
        });
    }
    union
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{AddObject, NewObject, OpResult, Transform2D, Vec2};

    fn session_with_images(bytes: &[&[u8]]) -> (Session, Vec<ObjectId>) {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut ids = Vec::new();
        for (index, bytes) in bytes.iter().enumerate() {
            let id = match session.exec(AddObject {
                name: format!("photo-{index}"),
                object: NewObject::Image {
                    width: 40.0,
                    height: 20.0,
                    bytes: bytes.to_vec(),
                },
                transform: Transform2D {
                    translation: Vec2::new(index as f32 * 100.0, 0.0),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) {
                OpResult::Done(id) => id,
                OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
            };
            ids.push(id);
        }
        (session, ids)
    }

    #[test]
    fn shared_image_rows_collapse_and_cycle() {
        let (session, ids) = session_with_images(&[b"same-bytes", b"same-bytes", b"other-bytes"]);
        let rows = asset_entries(&session);
        assert_eq!(rows.len(), 2);

        let shared = rows
            .iter()
            .find(|row| row.label().as_ref() == "photo-0")
            .expect("first shared image keeps the first name");
        let key = AssetRowKey::parse(shared.id()).expect("asset key");
        let object_ids = object_ids_for_row(&session, &key);
        assert_eq!(object_ids, vec![ids[0], ids[1]]);

        let mut state = None;
        assert_eq!(
            advance_asset_focus(&mut state, key, object_ids.clone()),
            Some(ids[0])
        );
        assert_eq!(
            advance_asset_focus(&mut state, key, object_ids.clone()),
            Some(ids[1])
        );
        assert_eq!(
            advance_asset_focus(&mut state, key, object_ids),
            Some(ids[0])
        );
    }

    #[test]
    fn a_new_row_restarts_the_cycle() {
        let image = AssetRowKey::Image(AssetId::from_digest([1; 32]));
        let object = AssetRowKey::Object(ObjectId::from_parts(7, 1).unwrap());
        let mut state = None;
        let first = ObjectId::from_parts(1, 1).unwrap();
        let second = ObjectId::from_parts(2, 1).unwrap();
        assert_eq!(
            advance_asset_focus(&mut state, image, vec![first, second]),
            Some(first)
        );
        assert_eq!(
            advance_asset_focus(&mut state, image, vec![first, second]),
            Some(second)
        );
        assert_eq!(
            advance_asset_focus(
                &mut state,
                object,
                vec![ObjectId::from_parts(7, 1).unwrap()]
            ),
            Some(ObjectId::from_parts(7, 1).unwrap())
        );
        assert_eq!(state.as_ref().map(|focus| focus.current_index), Some(0));
    }
}
