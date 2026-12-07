//! Platform host traits for OS services required by core workflows (ARCHITECTURE.md §3.4).

use crate::clipboard::ClipboardBundle;
use crate::math::Vec2;
use crate::ops::OpResult;
use crate::session::Session;

/// Measures platform text glyphs in world units.
pub trait TextMeasurer {
    /// Widest line width (world units) for a Bookmark label at `font_size`.
    fn measure_bookmark_max_line_width(&mut self, font_size: f32, text: &str) -> f32;

    /// Widest hard-line width (world units) for canvas text.
    ///
    /// `runs` are inline overrides in UTF-8 offsets of `text`. An empty slice
    /// shapes every line with `weight` and `italic`.
    fn measure_text_max_line_width(
        &mut self,
        font_size: f32,
        font_family: Option<&str>,
        weight: f32,
        italic: bool,
        letter_spacing: f32,
        kerning: bool,
        text: &str,
        runs: &[crate::data::TextRunStyle],
    ) -> f32;

    /// Monospace cell `(width, height)` in world units for an Ascii Artboard at `font_size`.
    fn measure_monospace_cell(&mut self, font_size: f32) -> Vec2;
}

/// Platform clipboard output bridge for serializing/exporting a [`ClipboardBundle`].
pub trait ClipboardEffects {
    fn write_bundle(&mut self, bundle: ClipboardBundle) -> Result<(), String>;
}

/// Combined platform host capability trait.
pub trait PlatformHost: TextMeasurer + ClipboardEffects {}

impl<T: TextMeasurer + ClipboardEffects> PlatformHost for T {}

impl Session {
    /// Captures the current selection as a [`ClipboardBundle`] and exports it via `clipboard`.
    ///
    /// Returns `Ok(false)` when nothing copyable is selected.
    pub fn copy_selection_to_host(
        &self,
        clipboard: &mut impl ClipboardEffects,
    ) -> Result<bool, String> {
        let selection: Vec<_> = self.selection().iter().collect();
        let expanded = crate::data::expand_frame_members(&self.document, &selection);
        let Some(bundle) = ClipboardBundle::capture(&self.document, &expanded) else {
            return Ok(false);
        };
        clipboard.write_bundle(bundle)?;
        Ok(true)
    }

    /// Exports the current selection via `clipboard` and deletes the selected objects in one undo step.
    ///
    /// Returns the number of deleted objects (`0` if nothing was selected or a modal gesture is active).
    pub fn cut_selection_to_host(
        &mut self,
        clipboard: &mut impl ClipboardEffects,
    ) -> Result<usize, String> {
        if self.active_modal().is_some() {
            return Ok(0);
        }
        let selection: Vec<_> = self.selection().iter().collect();
        let expanded = crate::data::expand_frame_members(&self.document, &selection);
        let Some(bundle) = ClipboardBundle::capture(&self.document, &expanded) else {
            return Ok(0);
        };
        clipboard.write_bundle(bundle)?;
        Ok(
            match self.exec(crate::ops::DeleteObjectIds { ids: expanded }) {
                OpResult::Done(count) => count,
                OpResult::Rejected(_) => 0,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Payload;
    use crate::data::{AsciiArtboard, Bookmark, Rgba, VectorPath};
    use crate::math::Transform2D;
    use crate::ops::{AddObject, CommittedEdit, NewObject, PasteObjects};

    struct TestHost {
        bundles: Vec<ClipboardBundle>,
        fail_clipboard: bool,
        cell_queries: usize,
    }

    impl TestHost {
        fn new() -> Self {
            Self {
                bundles: Vec::new(),
                fail_clipboard: false,
                cell_queries: 0,
            }
        }
    }

    impl TextMeasurer for TestHost {
        fn measure_bookmark_max_line_width(&mut self, font_size: f32, text: &str) -> f32 {
            let max_chars = text
                .split('\n')
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0);
            max_chars as f32 * font_size * 0.6
        }

        fn measure_text_max_line_width(
            &mut self,
            font_size: f32,
            _font_family: Option<&str>,
            _weight: f32,
            _italic: bool,
            _letter_spacing: f32,
            _kerning: bool,
            text: &str,
            _runs: &[crate::data::TextRunStyle],
        ) -> f32 {
            let max_chars = text
                .split('\n')
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0);
            max_chars as f32 * font_size * 0.6
        }

        fn measure_monospace_cell(&mut self, font_size: f32) -> Vec2 {
            self.cell_queries += 1;
            Vec2::new(font_size * 0.65, font_size * 1.25)
        }
    }

    impl ClipboardEffects for TestHost {
        fn write_bundle(&mut self, bundle: ClipboardBundle) -> Result<(), String> {
            if self.fail_clipboard {
                return Err("clipboard busy".to_string());
            }
            self.bundles.push(bundle);
            Ok(())
        }
    }

    #[test]
    fn bookmark_and_ascii_sync_use_text_measurer_without_history() {
        let mut host = TestHost::new();
        let mut bm = Bookmark::new("Milestone Alpha", Rgba::BLACK, Bookmark::DEFAULT_TEXT_COLOR);
        bm.measure_and_apply_width(&mut host);
        assert!(bm.width >= Bookmark::MIN_WIDTH);

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a1) = session.exec(AddObject {
            name: "a1".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii 1");
        };
        let OpResult::Done(a2) = session.exec(AddObject {
            name: "a2".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii 2");
        };

        let epoch_before = session.epoch();
        let history_before = session.history().len();
        let updated = session.sync_all_ascii_metrics(&mut host);
        assert_eq!(updated, 2);
        // Same font_size across both artboards must query the host once.
        assert_eq!(host.cell_queries, 1);
        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        let Payload::AsciiArtboard(board) = session.document().object_payload(a1).unwrap() else {
            panic!("ascii");
        };
        assert!((board.cell_width - AsciiArtboard::DEFAULT_FONT_SIZE * 0.65).abs() < 1e-4);

        // Modal lock prevents syncing the active artboard while allowing the unlocked one.
        assert!(
            session
                .invoke_payload_edit(a1, CommittedEdit::AsciiArtboard)
                .is_done()
        );
        let mut alt_board = AsciiArtboard::new();
        alt_board.font_size = 20.0;
        let _ = session.sync_ascii_cell_metrics(a2, 1.0, 1.0);
        assert_eq!(session.sync_all_ascii_metrics(&mut host), 1);
        assert!(session.modal_cancel().is_done());
    }

    #[test]
    fn copy_and_cut_selection_to_host_and_paste_round_trip() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut host = TestHost::new();

        // Empty selection returns Ok(false) / Ok(0).
        assert_eq!(session.copy_selection_to_host(&mut host), Ok(false));
        assert_eq!(session.cut_selection_to_host(&mut host), Ok(0));

        let OpResult::Done(id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        session.select_only(id);

        assert_eq!(session.copy_selection_to_host(&mut host), Ok(true));
        assert_eq!(host.bundles.len(), 1);
        assert_eq!(session.document().object_count(), 1);

        host.fail_clipboard = true;
        assert!(session.cut_selection_to_host(&mut host).is_err());
        assert_eq!(session.document().object_count(), 1);

        host.fail_clipboard = false;
        assert_eq!(session.cut_selection_to_host(&mut host), Ok(1));
        assert_eq!(session.document().object_count(), 0);
        assert_eq!(host.bundles.len(), 2);

        let bundle = host.bundles.pop().unwrap();
        assert!(
            session
                .exec(PasteObjects {
                    bundle,
                    anchor_center: Vec2::new(50.0, 60.0),
                })
                .is_done()
        );
        assert_eq!(session.document().object_count(), 1);
    }
}
