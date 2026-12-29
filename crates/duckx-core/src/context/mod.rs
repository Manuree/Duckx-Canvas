//! Editing context: mode, tool, selection, and viewport (ROADMAP 2.3).
//!
//! This is session state. It is not stored in the document and it is not an
//! operator.

use crate::ObjectId;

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
    EditAscii,
    EditComicGrid,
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
    Code,
    Markdown,
    Bookmark,
    ColorPalette,
    TodoList,
    ScheduledTasks,
    CopyFiles,
    AsciiArtboard,
    ComicGrid,
    Frame,
    Draw,
    Line,
    Arrow,
    Node,
    Flow,
}

impl ToolKind {
    /// Canonical string identifier matching the desktop/mobile toolbar button IDs.
    pub fn as_id(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Pan => "pan",
            Self::Rectangle => "rect",
            Self::Ellipse => "ellipse",
            Self::Polygon => "polygon",
            Self::Path => "path",
            Self::Image => "image",
            Self::Text => "text",
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Bookmark => "bookmark",
            Self::ColorPalette => "color_palette",
            Self::TodoList => "todo",
            Self::ScheduledTasks => "scheduled_tasks",
            Self::CopyFiles => "copy_files",
            Self::AsciiArtboard => "ascii",
            Self::ComicGrid => "comic_grid",
            Self::Frame => "frame",
            Self::Draw => "draw",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Node => "node",
            Self::Flow => "flow",
        }
    }

    /// Parses a toolbar button identifier into its [`ToolKind`].
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "select" => Some(Self::Select),
            "pan" => Some(Self::Pan),
            "rect" => Some(Self::Rectangle),
            "ellipse" => Some(Self::Ellipse),
            "polygon" => Some(Self::Polygon),
            "path" => Some(Self::Path),
            "image" => Some(Self::Image),
            "text" => Some(Self::Text),
            "code" => Some(Self::Code),
            "markdown" => Some(Self::Markdown),
            "bookmark" => Some(Self::Bookmark),
            "color_palette" => Some(Self::ColorPalette),
            "todo" => Some(Self::TodoList),
            "scheduled_tasks" => Some(Self::ScheduledTasks),
            "copy_files" => Some(Self::CopyFiles),
            "ascii" => Some(Self::AsciiArtboard),
            "comic_grid" => Some(Self::ComicGrid),
            "frame" | "container" => Some(Self::Frame),
            "draw" => Some(Self::Draw),
            "line" => Some(Self::Line),
            "arrow" => Some(Self::Arrow),
            "node" => Some(Self::Node),
            "flow" => Some(Self::Flow),
            _ => None,
        }
    }
}

/// Working state for one editing session.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    mode: EditorMode,
    tool: ToolKind,
    selection: Selection,
    viewport: Viewport,
    isolated_group: Option<ObjectId>,
}

impl Context {
    pub fn new(viewport: Viewport) -> Self {
        Self {
            mode: EditorMode::Object,
            tool: ToolKind::Select,
            selection: Selection::new(),
            viewport,
            isolated_group: None,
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

    pub fn isolated_group(&self) -> Option<ObjectId> {
        self.isolated_group
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.mode = mode;
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        self.tool = tool;
    }

    pub(crate) fn set_isolated_group(&mut self, group: Option<ObjectId>) {
        self.isolated_group = group;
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

#[cfg(test)]
mod tests {
    use super::ToolKind;

    #[test]
    fn tool_kind_id_round_trips_all_variants() {
        let all = [
            ToolKind::Select,
            ToolKind::Pan,
            ToolKind::Rectangle,
            ToolKind::Ellipse,
            ToolKind::Polygon,
            ToolKind::Path,
            ToolKind::Image,
            ToolKind::Text,
            ToolKind::Code,
            ToolKind::Markdown,
            ToolKind::Bookmark,
            ToolKind::ColorPalette,
            ToolKind::TodoList,
            ToolKind::ScheduledTasks,
            ToolKind::CopyFiles,
            ToolKind::AsciiArtboard,
            ToolKind::ComicGrid,
            ToolKind::Frame,
            ToolKind::Draw,
            ToolKind::Line,
            ToolKind::Arrow,
            ToolKind::Node,
        ];
        for tool in all {
            assert_eq!(ToolKind::from_id(tool.as_id()), Some(tool));
        }
        assert_eq!(ToolKind::from_id("frame"), Some(ToolKind::Frame));
        assert_eq!(ToolKind::from_id("table"), None);
        assert_eq!(ToolKind::from_id("unknown"), None);
    }
}
