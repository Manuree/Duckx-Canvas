//! GPUI implementations of [`duckx_core::TextMeasurer`] and [`duckx_core::ClipboardEffects`].

use duckx_core::{ClipboardBundle, ClipboardEffects, TextMeasurer, TextRunStyle, Vec2};
use gpui::{App, Window};

use crate::clipboard;
use crate::project::{
    measure_ascii_cell_size, measure_bookmark_max_line_width, measure_text_max_line_width,
};

pub(crate) struct GpuiTextMeasurer<'a>(pub(crate) &'a mut Window);

impl TextMeasurer for GpuiTextMeasurer<'_> {
    fn measure_bookmark_max_line_width(&mut self, font_size: f32, text: &str) -> f32 {
        measure_bookmark_max_line_width(self.0, font_size, text)
    }

    fn measure_text_max_line_width(
        &mut self,
        font_size: f32,
        font_family: Option<&str>,
        weight: f32,
        italic: bool,
        _letter_spacing: f32,
        _kerning: bool,
        text: &str,
        runs: &[TextRunStyle],
    ) -> f32 {
        measure_text_max_line_width(self.0, font_size, font_family, weight, italic, text, runs)
    }

    fn measure_monospace_cell(&mut self, font_size: f32) -> Vec2 {
        let (w, h) = measure_ascii_cell_size(self.0, font_size);
        Vec2::new(w, h)
    }
}

pub(crate) struct GpuiClipboardHost<'a>(pub(crate) &'a mut App);

impl ClipboardEffects for GpuiClipboardHost<'_> {
    fn write_bundle(&mut self, bundle: ClipboardBundle) -> Result<(), String> {
        clipboard::write_objects_to_clipboard(bundle, self.0).map(|_| ())
    }
}
