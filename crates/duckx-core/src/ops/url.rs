//! `object.url.set` — set or clear an embedded hyperlink URL on a Text, Image, SVG, or Path object.

use std::sync::Arc;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, sanitize_embedded_url};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Sets or clears the embedded hyperlink URL on `id` as one [`CommittedEdit::ObjectUrl`] undo step.
///
/// Whitespace-only or `None` values clear the embedded URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetObjectUrl {
    pub id: ObjectId,
    pub url: Option<String>,
}

impl SetObjectUrl {
    fn sanitized_target(&self) -> Option<Arc<str>> {
        self.url.as_deref().and_then(sanitize_embedded_url)
    }
}

impl OneShot for SetObjectUrl {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(payload) = document.object_payload(self.id) else {
            return false;
        };
        if !payload.supports_url() {
            return false;
        }
        let target = self.sanitized_target();
        payload.url() != target.as_deref()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !before.supports_url() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let target = self.sanitized_target();
        let mut after = before.clone();
        if !after.set_url(target) {
            return OpResult::Done(());
        }

        // Retain `before` and `after` for the history delta (important when `before` is an
        // `Image` or `Svg` holding an asset reference, matching `ApplyPayloads`).
        session.document.retain_payload(&before);
        if !session.document.replace_payload(self.id, after.clone()) {
            session.document.release_payload(&before);
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.document.retain_payload(&after);
        session.commit_held(
            CommittedEdit::ObjectUrl,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Bookmark, Rgba, Text, VectorPath, normalize_open_url};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    #[test]
    fn set_edit_clear_undo_redo_across_supported_payloads() {
        let mut s = session();
        let OpResult::Done(text_id) = s.exec(AddObject {
            name: "T".into(),
            object: NewObject::Text(Text::new("Hello")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };
        let OpResult::Done(shape_id) = s.exec(AddObject {
            name: "R".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 50.0, 4.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path");
        };
        let OpResult::Done(image_id) = s.exec(AddObject {
            name: "I".into(),
            object: NewObject::Image {
                width: 64.0,
                height: 64.0,
                bytes: b"img-bytes".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let OpResult::Done(svg_id) = s.exec(AddObject {
            name: "S".into(),
            object: NewObject::Svg {
                width: 32.0,
                height: 32.0,
                color: Rgba::BLACK,
                preserve_colors: false,
                bytes: br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg");
        };

        let img_asset = s
            .document()
            .object_payload(image_id)
            .unwrap()
            .asset_id()
            .unwrap();
        let svg_asset = s
            .document()
            .object_payload(svg_id)
            .unwrap()
            .asset_id()
            .unwrap();

        for (id, raw, expected) in [
            (text_id, "  https://duckx.dev  ", "https://duckx.dev"),
            (shape_id, "example.com/shape", "example.com/shape"),
            (
                image_id,
                "https://example.com/img.png",
                "https://example.com/img.png",
            ),
            (svg_id, "mailto:team@duckx.dev", "mailto:team@duckx.dev"),
        ] {
            assert!(
                s.exec(SetObjectUrl {
                    id,
                    url: Some(raw.to_string()),
                })
                .is_done()
            );
            assert_eq!(s.history().last_edit(), Some(CommittedEdit::ObjectUrl));
            assert_eq!(
                s.document().object_payload(id).unwrap().url(),
                Some(expected)
            );
        }

        // Asset bytes remain intact after Image and SVG URL edits.
        assert!(s.document().asset_bytes(img_asset).is_some());
        assert!(s.document().asset_bytes(svg_asset).is_some());

        // Setting the exact same URL again is rejected cleanly without an undo step.
        let before_len = s.history().len();
        assert_eq!(
            s.exec(SetObjectUrl {
                id: text_id,
                url: Some("https://duckx.dev".into()),
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(s.history().len(), before_len);

        // Whitespace-only clears the URL.
        assert!(
            s.exec(SetObjectUrl {
                id: text_id,
                url: Some("   ".into()),
            })
            .is_done()
        );
        assert_eq!(s.document().object_payload(text_id).unwrap().url(), None);

        // Undo restores the previous URL; redo clears it again.
        assert!(s.undo());
        assert_eq!(
            s.document().object_payload(text_id).unwrap().url(),
            Some("https://duckx.dev")
        );
        assert!(s.redo());
        assert_eq!(s.document().object_payload(text_id).unwrap().url(), None);

        // Clearing an already-empty URL is rejected.
        assert_eq!(
            s.exec(SetObjectUrl {
                id: text_id,
                url: None,
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );
    }

    #[test]
    fn unsupported_payload_rejects_set_object_url() {
        let mut s = session();
        let OpResult::Done(bm_id) = s.exec(AddObject {
            name: "Bookmark".into(),
            object: NewObject::Bookmark(Bookmark::new("Section", Rgba::TRANSPARENT, Rgba::BLACK)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add bookmark");
        };
        assert_eq!(
            s.exec(SetObjectUrl {
                id: bm_id,
                url: Some("https://example.com".into()),
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );
    }

    #[test]
    fn normalize_open_url_adds_https_when_scheme_missing() {
        assert_eq!(
            normalize_open_url("  example.com/path "),
            "https://example.com/path"
        );
        assert_eq!(normalize_open_url("https://duckx.dev"), "https://duckx.dev");
        assert_eq!(
            normalize_open_url("http://localhost:8080"),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize_open_url("mailto:hi@example.com"),
            "mailto:hi@example.com"
        );
        assert_eq!(
            normalize_open_url("MAILTO:hi@example.com"),
            "MAILTO:hi@example.com"
        );
        assert_eq!(normalize_open_url("tel:+123456789"), "tel:+123456789");
        assert_eq!(normalize_open_url("   "), "");
    }
}
