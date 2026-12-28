//! `object.add` (ROADMAP 2.4).

use crate::ObjectId;
use crate::context::Context;
use crate::data::{
    AsciiArtboard, Bookmark, CodeBlock, ColorPalette, ComicGrid, CopyFiles, Document, DocumentError, Draw, Flow,
    Frame, Group, Line, Markdown, NodePayload, Rgba, ScheduledTasks, Text, TodoList, VectorPath,
};
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Kind-specific payload for [`AddObject`].
#[derive(Clone, Debug, PartialEq)]
pub enum NewObject {
    Path(VectorPath),
    Image {
        width: f32,
        height: f32,
        bytes: Vec<u8>,
    },
    AnimatedImage {
        width: f32,
        height: f32,
        bytes: Vec<u8>,
    },
    Svg {
        width: f32,
        height: f32,
        color: Rgba,
        preserve_colors: bool,
        bytes: Vec<u8>,
    },
    Text(Text),
    CodeBlock(CodeBlock),
    Markdown(Markdown),
    Bookmark(Bookmark),
    ColorPalette(ColorPalette),
    TodoList(TodoList),
    ScheduledTasks(ScheduledTasks),
    CopyFiles(CopyFiles),
    AsciiArtboard(AsciiArtboard),
    ComicGrid(ComicGrid),
    Frame(Frame),
    Group(Group),
    Draw(Draw),
    Line(Line),
    Node(NodePayload),
    PluginObject(crate::data::PluginObject),
    /// Placed at the root. The transform and parent of the [`AddObject`] are ignored.
    Flow(Flow),
}

/// Inserts one path, image, or text box and selects it.
#[derive(Clone, Debug, PartialEq)]
pub struct AddObject {
    pub name: String,
    pub object: NewObject,
    pub transform: Transform2D,
    pub parent: Option<ObjectId>,
}

fn insert_new_object(document: &mut Document, item: AddObject) -> Result<ObjectId, DocumentError> {
    match item.object {
        NewObject::Path(path) => document.add_path(item.name, path, item.transform, item.parent),
        NewObject::Image {
            width,
            height,
            bytes,
        } => document.add_image(
            item.name,
            width,
            height,
            &bytes,
            item.transform,
            item.parent,
        ),
        NewObject::AnimatedImage {
            width,
            height,
            bytes,
        } => document.add_animated_image(
            item.name,
            width,
            height,
            &bytes,
            item.transform,
            item.parent,
        ),
        NewObject::Svg {
            width,
            height,
            color,
            preserve_colors,
            bytes,
        } => document.add_svg(
            item.name,
            width,
            height,
            color,
            preserve_colors,
            &bytes,
            item.transform,
            item.parent,
        ),
        NewObject::Text(text) => document.add_text(item.name, text, item.transform, item.parent),
        NewObject::CodeBlock(code_block) => {
            document.add_code_block(item.name, code_block, item.transform, item.parent)
        }
        NewObject::Markdown(markdown) => {
            document.add_markdown(item.name, markdown, item.transform, item.parent)
        }
        NewObject::Bookmark(bookmark) => {
            document.add_bookmark(item.name, bookmark, item.transform, item.parent)
        }
        NewObject::ColorPalette(palette) => {
            document.add_color_palette(item.name, palette, item.transform, item.parent)
        }
        NewObject::PluginObject(plugin_object) => {
            document.add_plugin_object(item.name, plugin_object, item.transform, item.parent)
        }
        NewObject::TodoList(todo_list) => {
            document.add_todo_list(item.name, todo_list, item.transform, item.parent)
        }
        NewObject::ScheduledTasks(scheduled_tasks) => {
            document.add_scheduled_tasks(item.name, scheduled_tasks, item.transform, item.parent)
        }
        NewObject::CopyFiles(copy_files) => {
            document.add_copy_files(item.name, copy_files, item.transform, item.parent)
        }
        NewObject::AsciiArtboard(ascii_artboard) => {
            document.add_ascii_artboard(item.name, ascii_artboard, item.transform, item.parent)
        }
        NewObject::ComicGrid(comic_grid) => {
            document.add_comic_grid(item.name, comic_grid, item.transform, item.parent)
        }
        NewObject::Frame(frame) => {
            document.add_frame(item.name, frame, item.transform, item.parent)
        }
        NewObject::Group(group) => {
            document.add_group(item.name, group, item.transform, item.parent)
        }
        NewObject::Draw(draw) => document.add_draw(item.name, draw, item.transform, item.parent),
        NewObject::Line(line) => document.add_line(item.name, line, item.transform, item.parent),
        NewObject::Node(node) => document.add_node(item.name, node, item.transform, item.parent),
        NewObject::Flow(flow) => document.add_flow(item.name, flow),
    }
}

impl OneShot for AddObject {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        match self.parent {
            Some(parent) => document.object(parent).is_some(),
            None => true,
        }
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        match insert_new_object(&mut session.document, self) {
            Ok(id) => {
                let state = session
                    .document
                    .snapshot(id)
                    .expect("inserted object has a payload");
                session.select_only(id);
                session.commit(
                    CommittedEdit::ObjectAdd,
                    vec![ObjectDelta::Add { id, state }],
                );
                OpResult::Done(id)
            }
            Err(err) => OpResult::Rejected(OpReject::Document(err)),
        }
    }
}

/// Inserts multiple objects atomically in a single undo step and selects all of them.
#[derive(Clone, Debug, PartialEq)]
pub struct AddObjectsBatch {
    pub items: Vec<AddObject>,
}

impl OneShot for AddObjectsBatch {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !self.items.is_empty()
            && self
                .items
                .iter()
                .all(|item| item.parent.is_none_or(|p| document.object(p).is_some()))
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let mut ids = Vec::with_capacity(self.items.len());
        for item in self.items {
            match insert_new_object(&mut session.document, item) {
                Ok(id) => ids.push(id),
                Err(err) => {
                    for inserted in ids {
                        session.document.remove_object(inserted);
                    }
                    return OpResult::Rejected(OpReject::Document(err));
                }
            }
        }
        let deltas = ids
            .iter()
            .filter_map(|&id| {
                let state = session.document.snapshot(id)?;
                Some(ObjectDelta::Add { id, state })
            })
            .collect();
        session.select_set(ids.iter().copied());
        session.commit(CommittedEdit::ObjectAdd, deltas);
        OpResult::Done(ids)
    }
}
