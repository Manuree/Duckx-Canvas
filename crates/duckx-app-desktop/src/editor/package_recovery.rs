//! Package-open recovery modal state and actions.

use duckx_core::{AddObject, AssetId, NewObject, RecoveryReport, Transform2D, Vec2};
use gpui::{Context, ScrollHandle, Window};

use super::Editor;

#[derive(Clone, Debug)]
pub(crate) struct RecoveryRow {
    pub message: String,
    pub object_key: Option<String>,
    pub asset_id: Option<AssetId>,
    pub place_asset: bool,
}

#[derive(Default)]
pub(crate) struct PackageRecoveryState {
    pub open: bool,
    pub rows: Vec<RecoveryRow>,
    pub scroll: ScrollHandle,
}

impl PackageRecoveryState {
    pub fn reset(&mut self) {
        self.open = false;
        self.rows.clear();
    }

    pub fn close_popovers(&mut self) {}
}

fn parse_asset_id(hex: &str) -> Option<AssetId> {
    if hex.len() != 64 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(AssetId::from_digest(bytes))
}

impl Editor {
    pub(crate) fn open_package_recovery_modal(&mut self, report: RecoveryReport) {
        if !report.has_abnormalities() {
            self.package_recovery.reset();
            return;
        }
        let mut rows = Vec::new();
        for issue in report.issues {
            if issue.code == "unreferenced_asset" {
                continue;
            }
            rows.push(RecoveryRow {
                message: issue.message,
                object_key: issue.object_key,
                asset_id: None,
                place_asset: false,
            });
        }
        for asset in report.unreferenced_assets {
            rows.push(RecoveryRow {
                message: format!(
                    "Unreferenced asset `{}`. Place it on the canvas or skip it.",
                    asset.filename
                ),
                object_key: None,
                asset_id: parse_asset_id(&asset.asset_id),
                place_asset: true,
            });
        }
        self.package_recovery.rows = rows;
        self.package_recovery.open = true;
        self.session.mark_dirty();
    }

    pub(crate) fn close_package_recovery_modal(&mut self, cx: &mut Context<Self>) {
        self.package_recovery.open = false;
        cx.notify();
    }

    pub(crate) fn focus_recovery_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.package_recovery.rows.get(index) else {
            return;
        };
        let Some(key) = row.object_key.clone() else {
            return;
        };
        let Some(id) = self.session.document().object_by_key(&key) else {
            return;
        };
        self.session.select_only(id);
        if self.fit_objects(&[id]) {
            self.viewport_focus_restore = true;
            self.note_zoom_interaction(cx);
        }
        self.set_tool("select", window, cx);
        cx.notify();
    }

    pub(crate) fn place_recovery_asset(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.package_recovery.rows.get(index).cloned() else {
            return;
        };
        let Some(asset_id) = row.asset_id else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(asset_id) else {
            return;
        };
        let (width, height) = duckx_core::image_dimensions_from_bytes(&bytes)
            .map(|(w, h)| (w as f32, h as f32))
            .unwrap_or((160.0, 100.0));
        let count = self.session.document().object_count() as f32;
        let transform = Transform2D {
            translation: Vec2::new(40.0 + count * 16.0, 40.0 + count * 16.0),
            rotation: 0.0,
            scale: Vec2::new(1.0, 1.0),
        };
        let name = self
            .session
            .document()
            .pinned_assets()
            .get(&asset_id)
            .cloned()
            .unwrap_or_else(|| "Recovered image".into());
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Image {
                width,
                height,
                bytes: bytes.to_vec(),
            },
            transform,
            parent: None,
        });
        if let Some(row) = self.package_recovery.rows.get_mut(index) {
            row.place_asset = false;
            row.message = "Placed unreferenced asset on the canvas".into();
        }
        cx.notify();
    }

    pub(crate) fn skip_recovery_asset(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.package_recovery.rows.get_mut(index) {
            row.place_asset = false;
            row.message = "Skipped unreferenced asset; it stays in the package on Save".into();
        }
        cx.notify();
    }
}
