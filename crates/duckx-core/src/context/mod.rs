//! Editing context: mode, tool, selection, and viewport (ROADMAP 2.3).
//!
//! This is session state. It is not stored in the document and it is not an
//! operator.

mod selection;
mod viewport;

pub use selection::Selection;
pub use viewport::Viewport;

/// Mutually exclusive editing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorMode {
    #[default]
    Object,
    EditPath,
    DrawInk,
    EditText,
}

/// Tool armed for the next pointer gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    #[default]
    Select,
    Pan,
    Rectangle,
    Ellipse,
    Polygon,
    Path,
    Image,
    Text,
    Draw,
}

/// Working state for one editing session.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    mode: EditorMode,
    tool: ToolKind,
    selection: Selection,
    viewport: Viewport,
}

impl Context {
    pub fn new(viewport: Viewport) -> Self {
        Self {
            mode: EditorMode::Object,
            tool: ToolKind::Select,
            selection: Selection::new(),
            viewport,
        }
    }

    pub fn mode(&self) -> EditorMode {
        self.mode
    }

    pub fn tool(&self) -> ToolKind {
        self.tool
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.mode = mode;
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        self.tool = tool;
    }

    pub fn viewport_mut(&mut self) -> &mut Viewport {
        &mut self.viewport
    }

    pub(crate) fn selection_mut(&mut self) -> &mut Selection {
        &mut self.selection
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new(Viewport::default())
    }
}
