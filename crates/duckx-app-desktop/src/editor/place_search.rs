//! Shift+A place search.
//!
//! One catalog lists every object the canvas can place. Canvas tools live in
//! [`CANVAS_PLACEABLES`]. Every [`NodeKind`] is appended from [`NodeKind::ALL`],
//! so a new node shows up here without a second list. Add a row to
//! [`CANVAS_PLACEABLES`] when a new box, tool, or future object should be
//! searchable. Add a [`PlaceAction`] variant when placement is neither a tool
//! id nor a node kind.

use duckx_core::{
    EditorMode, ImportSharedNodes, NodeCategory, NodeKind, ShareError, ToolKind,
    decode_node_share_code,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, Point, SharedString, Size, Styled, Window, div, point, px,
};
use gpui_duckx::{
    Combobox, Density, DropdownItem, DropdownOption, SnackbarKind, Theme, canvas_safe_insets,
};

use super::Editor;
use super::nodes::NodeToolMode;

const MENU_W: f32 = 320.0;
const MENU_MAX_H: f32 = 360.0;

/// Extra place-search words for Noise. The label and `node:noise` value already match "noise".
const NOISE_SEARCH_TEXT: &str =
    "Perlin, simplex, Worley, Voronoi, clouds, marble, wood, grunge, white, gaussian, monochrome, rgb, film grain, grain";
/// Extra place-search words for Tile.
const TILE_SEARCH_TEXT: &str = "repeat, pattern, seamless, grid, mosaic, brick, mirror";
const MATH_SEARCH_TEXT: &str =
    "add, subtract, multiply, divide, power, log, sqrt, abs, min, max, compare, smooth, round, floor, ceil, fract, modulo, wrap, snap, pingpong, sin, cos, tan, asin, acos, atan, radians, degrees, clamp";
const VECTOR_MATH_SEARCH_TEXT: &str =
    "normal, dot, cross, normalize, reflect, refract, project, faceforward, distance, length, scale, signed, vector3, tangent";
const MAP_RANGE_SEARCH_TEXT: &str =
    "remap, range, linear, stepped, smoothstep, smootherstep, normalize, contrast, clamp";
const CLAMP_SEARCH_TEXT: &str = "limit, min, max, range, saturate, clip";
const BOOLEAN_SEARCH_TEXT: &str = "bool, true, false, toggle, flag, switch, constant";
const LOGIC_SEARCH_TEXT: &str =
    "boolean math, and, or, not, nand, nor, xor, xnor, equal, not equal, imply, nimply, subtract, gate";
const COMPARE_SEARCH_TEXT: &str =
    "compare, less than, greater than, equal, not equal, epsilon, number, vector, color, text, bool";
const IF_ELSE_SEARCH_TEXT: &str =
    "if, else, switch, branch, condition, ternary, select, route, true, false";
const TEXT_NODE_SEARCH_TEXT: &str = "text, string, literal, constant, value, input";
const TO_TEXT_SEARCH_TEXT: &str = "format, number, bool, vector, color, hex, rgb, rgba, pad, decimals, to string";
const PARSE_TEXT_SEARCH_TEXT: &str = "parse, number, bool, color, hex, rgb, rgba, string to number, valid";
const JOIN_TEXT_SEARCH_TEXT: &str = "join, concat, combine, merge, delimiter, separator, string";
const TEXT_TEMPLATE_SEARCH_TEXT: &str = "template, format, interpolate, placeholder, braces, prompt, filename";
const REPLACE_TEXT_SEARCH_TEXT: &str = "replace, find, substitute, regex, case sensitive, string";
const TEXT_TRANSFORM_SEARCH_TEXT: &str = "uppercase, lowercase, title, sentence, swap, camelcase, snakecase, kebabcase, trim, collapse, single line, blank lines, reverse, sort, unique, wrap, slugify, markdown, strip";
const SLICE_SPLIT_TEXT_SEARCH_TEXT: &str = "slice, substring, split, pick, index, line, regex, extract, group, delimiter";
const TEXT_INFO_SEARCH_TEXT: &str = "length, count, chars, characters, words, lines, empty, stats";
const TEXT_MATCH_SEARCH_TEXT: &str = "match, contains, starts with, ends with, equals, regex, is empty, check, condition";
const TEXT_TO_IMAGE_SEARCH_TEXT: &str = "render text, watermark, caption, badge, typography, label, raster, image";
const IMAGE_TO_TEXT_SEARCH_TEXT: &str = "ocr, extract text, scan, read image, openthai, ppocr, vision";
const REROUTE_SEARCH_TEXT: &str =
    "reroute, hub, junction, relay, dot, pass, wire, split, merge, route, switch";

/// What choosing a search row arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceAction {
    /// Existing canvas tool id, including objects that still toast "coming soon".
    Tool(&'static str),
    Node(NodeKind),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PlaceSearchUi {
    open: bool,
    generation: u64,
}

impl PlaceSearchUi {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn open(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.open = true;
    }

    /// Returns whether the panel was open.
    pub(crate) fn close(&mut self) -> bool {
        let was_open = self.open;
        self.open = false;
        was_open
    }
}

struct CanvasPlaceable {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    coming_soon: bool,
}

/// Canvas objects the search can arm.
///
/// Keep this aligned with the tool dock. `coming_soon` rows still call
/// `Editor::set_tool`, which shows the existing toast.
const CANVAS_PLACEABLES: &[CanvasPlaceable] = &[
    CanvasPlaceable {
        id: "rect",
        label: "Rectangle",
        icon: "square",
        group: "Shapes",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "ellipse",
        label: "Ellipse",
        icon: "circle",
        group: "Shapes",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "polygon",
        label: "Polygon",
        icon: "hexagon",
        group: "Shapes",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "path",
        label: "Path",
        icon: "vector-bezier",
        group: "Draw",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "draw",
        label: "Draw",
        icon: "pencil",
        group: "Draw",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "line",
        label: "Line",
        icon: "minus",
        group: "Draw",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "arrow",
        label: "Arrow",
        icon: "arrow-right",
        group: "Draw",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "image",
        label: "Image",
        icon: "photo",
        group: "Content",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "text",
        label: "Text",
        icon: "letter-t",
        group: "Content",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "code",
        label: "Code",
        icon: "code",
        group: "Content",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "markdown",
        label: "Markdown",
        icon: "markdown",
        group: "Content",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "bookmark",
        label: "Bookmark",
        icon: "bookmark",
        group: "Content",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "todo",
        label: "Todo List",
        icon: "list-check",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "color_palette",
        label: "Color Palette",
        icon: "palette",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "scheduled_tasks",
        label: "Scheduled Tasks",
        icon: "calendar",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "ascii",
        label: "Ascii Artboard",
        icon: "grid-dots",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "comic_grid",
        label: "Comic Grid",
        icon: "layout-collage",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "copy_files",
        label: "Copy Files",
        icon: "files",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "frame",
        label: "Container",
        icon: "package",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "flow",
        label: "Flow",
        icon: "sitemap",
        group: "Utility",
        coming_soon: false,
    },
    CanvasPlaceable {
        id: "table",
        label: "Table",
        icon: "table",
        group: "Utility",
        coming_soon: true,
    },
];

pub(crate) fn is_place_search_shortcut(key: &str, mods: gpui::Modifiers) -> bool {
    mods.shift && !mods.control && !mods.platform && !mods.alt && key.eq_ignore_ascii_case("a")
}

pub(crate) fn placeable_items() -> Vec<DropdownItem> {
    let mut items = Vec::new();
    let mut current_group: Option<&str> = None;
    for entry in CANVAS_PLACEABLES {
        if current_group != Some(entry.group) {
            items.push(DropdownItem::group(entry.group));
            current_group = Some(entry.group);
        }
        let mut option =
            DropdownOption::new(format!("tool:{}", entry.id), entry.label).icon(entry.icon);
        if entry.coming_soon {
            option = option.description("Coming soon");
        }
        items.push(DropdownItem::from(option));
    }
    for cat in NodeCategory::ALL {
        let subcats = cat.subcategories();
        if subcats.is_empty() {
            let kinds: Vec<NodeKind> = NodeKind::in_category(cat).collect();
            if kinds.is_empty() {
                continue;
            }
            items.push(DropdownItem::group(cat.label()));
            for kind in kinds {
                items.push(placeable_node_item(kind));
            }
        } else {
            for sub in subcats {
                let kinds: Vec<NodeKind> = NodeKind::in_subcategory(*sub).collect();
                if kinds.is_empty() {
                    continue;
                }
                items.push(DropdownItem::group(format!(
                    "{} › {}",
                    cat.label(),
                    sub.label()
                )));
                for kind in kinds {
                    items.push(placeable_node_item(kind));
                }
            }
        }
    }
    items
}

fn placeable_node_item(kind: NodeKind) -> DropdownItem {
    let mut option = DropdownOption::new(format!("node:{}", kind.as_str()), kind.default_title())
        .icon(kind.icon());
    if kind == NodeKind::Noise {
        option = option.description(NOISE_SEARCH_TEXT);
    } else if kind == NodeKind::Tile {
        option = option.description(TILE_SEARCH_TEXT);
    } else if kind == NodeKind::Math {
        option = option.description(MATH_SEARCH_TEXT);
    } else if kind == NodeKind::VectorMath {
        option = option.description(VECTOR_MATH_SEARCH_TEXT);
    } else if kind == NodeKind::MapRange {
        option = option.description(MAP_RANGE_SEARCH_TEXT);
    } else if kind == NodeKind::Clamp {
        option = option.description(CLAMP_SEARCH_TEXT);
    } else if kind == NodeKind::Boolean {
        option = option.description(BOOLEAN_SEARCH_TEXT);
    } else if kind == NodeKind::Logic {
        option = option.description(LOGIC_SEARCH_TEXT);
    } else if kind == NodeKind::Compare {
        option = option.description(COMPARE_SEARCH_TEXT);
    } else if kind == NodeKind::IfElse {
        option = option.description(IF_ELSE_SEARCH_TEXT);
    } else if kind == NodeKind::Text {
        option = option.description(TEXT_NODE_SEARCH_TEXT);
    } else if kind == NodeKind::ToText {
        option = option.description(TO_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::ParseText {
        option = option.description(PARSE_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::JoinText {
        option = option.description(JOIN_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::TextTemplate {
        option = option.description(TEXT_TEMPLATE_SEARCH_TEXT);
    } else if kind == NodeKind::ReplaceText {
        option = option.description(REPLACE_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::TextTransform {
        option = option.description(TEXT_TRANSFORM_SEARCH_TEXT);
    } else if kind == NodeKind::SliceSplitText {
        option = option.description(SLICE_SPLIT_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::TextInfo {
        option = option.description(TEXT_INFO_SEARCH_TEXT);
    } else if kind == NodeKind::TextMatch {
        option = option.description(TEXT_MATCH_SEARCH_TEXT);
    } else if kind == NodeKind::TextToImage {
        option = option.description(TEXT_TO_IMAGE_SEARCH_TEXT);
    } else if kind == NodeKind::ImageToText {
        option = option.description(IMAGE_TO_TEXT_SEARCH_TEXT);
    } else if kind == NodeKind::Reroute {
        option = option.description(REROUTE_SEARCH_TEXT);
    }
    DropdownItem::from(option)
}

pub(crate) fn resolve_placeable(value: &str) -> Option<PlaceAction> {
    if let Some(id) = value.strip_prefix("tool:") {
        return CANVAS_PLACEABLES
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| PlaceAction::Tool(entry.id));
    }
    if let Some(name) = value.strip_prefix("node:") {
        return NodeKind::parse(name).map(PlaceAction::Node);
    }
    None
}

pub(crate) fn share_code_items(query: &str) -> Vec<DropdownItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    match decode_node_share_code(trimmed) {
        Ok(graph) => {
            let n = graph.nodes.len();
            let wires = graph.connections.len();
            let node_word = if n == 1 { "node" } else { "nodes" };
            let title = format!("Import {n} {node_word}");

            let mut preview_names: Vec<String> = graph
                .nodes
                .iter()
                .filter(|node| node.parent.is_none())
                .take(3)
                .map(|node| node.name.clone())
                .collect();
            if preview_names.is_empty() {
                preview_names = graph
                    .nodes
                    .iter()
                    .take(3)
                    .map(|node| node.name.clone())
                    .collect();
            }
            let top_total = graph.nodes.iter().filter(|node| node.parent.is_none()).count();
            let total_shown = if top_total > 0 { top_total } else { n };
            let mut preview = preview_names.join(", ");
            if total_shown > preview_names.len() {
                preview.push_str(&format!(", +{} more", total_shown - preview_names.len()));
            }
            let desc = if wires > 0 {
                let wire_word = if wires == 1 { "wire" } else { "wires" };
                format!("{wires} {wire_word} · {preview}")
            } else {
                preview
            };

            vec![
                DropdownItem::group("Share Code"),
                DropdownItem::from(
                    DropdownOption::new(format!("share:{trimmed}"), title)
                        .icon("share")
                        .description(desc),
                ),
            ]
        }
        Err(err)
            if matches!(
                err,
                ShareError::ChecksumMismatch
                    | ShareError::UnsupportedVersion(_)
                    | ShareError::UnsupportedScope(_)
                    | ShareError::PayloadTooLarge
                    | ShareError::InvalidGraph(_)
            ) || trimmed.to_ascii_lowercase().starts_with("duckx:") =>
        {
            vec![
                DropdownItem::group("Share Code"),
                DropdownItem::from(
                    DropdownOption::new("share_error", "Invalid Share Code")
                        .icon("share-off")
                        .description(err.to_string())
                        .disabled(true),
                ),
            ]
        }
        Err(_) => Vec::new(),
    }
}

impl Editor {
    pub(super) fn handle_workspace_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ai_nodes.any_prompt_input_focused(window, cx) {
            return false;
        }
        if is_place_search_shortcut(ev.keystroke.key.as_str(), ev.keystroke.modifiers)
            && (self.place_search_allowed() || self.place_search.is_open())
        {
            self.toggle_place_search(window, cx);
            return true;
        }
        if self.handle_rename_shortcut(ev, window, cx) {
            return true;
        }
        if self.handle_group_shortcut(ev, cx) {
            return true;
        }
        if self.handle_path_select_shortcut(ev, cx) {
            return true;
        }
        if self.handle_path_edit_shortcuts(ev, window, cx) {
            return true;
        }
        if self.handle_ascii_edit_key(ev, cx) {
            return true;
        }
        if self.handle_nudge_key(ev, cx) {
            return true;
        }
        self.handle_focus_key(ev, window, cx)
    }

    fn handle_rename_shortcut(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if mods.control
            || mods.platform
            || mods.alt
            || mods.shift
            || !key.eq_ignore_ascii_case("f2")
            || self.focus_keys_blocked()
        {
            return false;
        }
        if self.session.selection().len() != 1 {
            return false;
        }
        let Some(target) = self.session.selection().iter().next() else {
            return false;
        };
        match self.session.document().object_payload(target) {
            Some(duckx_core::Payload::Frame(_)) => {
                self.begin_frame_name_edit(target, window, cx);
                true
            }
            Some(
                duckx_core::Payload::Group(_)
                | duckx_core::Payload::Image(_)
                | duckx_core::Payload::AnimatedImage(_),
            ) => {
                self.begin_object_bar_name_edit(target, window, cx);
                true
            }
            Some(duckx_core::Payload::Node(node))
                if !matches!(
                    node.params,
                    duckx_core::NodeParams::GroupInput | duckx_core::NodeParams::GroupOutput
                ) =>
            {
                self.begin_node_name_edit(target, window, cx);
                true
            }
            _ => false,
        }
    }

    fn handle_group_shortcut(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if !(mods.control || mods.platform) || mods.alt || !key.eq_ignore_ascii_case("g") {
            return false;
        }
        if self.inline_edit.target.is_some()
            || self.session.active_modal().is_some()
            || self.place_search.is_open()
        {
            return false;
        }
        if mods.shift {
            self.ungroup_selection(cx);
        } else {
            self.group_selection(cx);
        }
        true
    }

    pub(crate) fn close_place_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.place_search.close() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn place_search_allowed(&self) -> bool {
        self.drag.is_none()
            && self.polygon_pending.is_none()
            && self.session.active_modal().is_none()
            && self.inline_edit.target.is_none()
            && self.session.context().mode() == EditorMode::Object
            && !self.chrome.settings_open
            && !self.chrome.new_doc_modal_open
            && !self.chrome.open_doc_modal_open
            && !self.custom_svg.is_modal_open()
            && !self.frame_sync.has_pending_append()
            && self.doc_io.file_op.is_none()
            && self.nodes.output_place.is_none()
            && self.nodes.flow.is_idle()
            && self.nodes.place_picker.is_none()
            && self
                .copy_files
                .modal
                .as_ref()
                .is_none_or(|modal| modal.headless)
    }

    pub(super) fn toggle_place_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.place_search.is_open() {
            self.close_place_search(window, cx);
            return;
        }
        self.menu = None;
        self.close_transient_popovers();
        self.place_search.open();
        cx.notify();
    }

    fn choose_placeable(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(raw_code) = value.strip_prefix("share:") {
            match decode_node_share_code(raw_code) {
                Ok(graph) => {
                    let node_count = graph.nodes.len();
                    let pan = self.session.context().viewport().pan();
                    let token = format!("share:{raw_code}");
                    let anchor_center = self.resolve_paste_anchor(&token, pan);
                    self.close_place_search(window, cx);
                    if self
                        .session
                        .exec(ImportSharedNodes {
                            graph,
                            anchor_center,
                        })
                        .is_done()
                    {
                        self.bento.popover_open = false;
                        self.bento.session = None;
                        self.session.set_tool(ToolKind::Select);
                        self.sync_copy_files_after_document_mutation();
                        self.focus.focus(window, cx);
                        let label = if node_count == 1 { "node" } else { "nodes" };
                        self.show_toast(
                            SnackbarKind::Info,
                            format!("Imported {node_count} shared {label}"),
                            cx,
                        );
                        cx.notify();
                    }
                }
                Err(err) => {
                    self.close_place_search(window, cx);
                    self.show_toast(
                        SnackbarKind::Error,
                        format!("Invalid share code: {err}"),
                        cx,
                    );
                }
            }
            return;
        }
        if let Some(script_id) = value.strip_prefix("plugin_script:") {
            self.close_place_search(window, cx);
            self.run_plugin_script(script_id, serde_json::json!({}), window, cx);
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        if let Some(type_id) = value.strip_prefix("plugin_obj:") {
            if let Some(schema) = self
                .ai
                .plugin_objects
                .iter()
                .find(|o| o.type_id == type_id)
                .cloned()
            {
                self.close_place_search(window, cx);
                self.place_plugin_object(&schema, window, cx);
                self.focus.focus(window, cx);
                cx.notify();
                return;
            }
            self.close_place_search(window, cx);
            return;
        }
        if let Some(type_id) = value.strip_prefix("plugin:") {
            if let Some(schema) = self
                .ai
                .plugin_nodes
                .iter()
                .find(|n| n.type_id == type_id)
                .cloned()
            {
                self.close_place_search(window, cx);
                self.set_tool("node", window, cx);
                self.nodes.pending_custom_node = Some(self.ai.custom_node_data_for_schema(&schema));
                self.nodes.tool_mode = NodeToolMode::Place(NodeKind::Custom);
                self.focus.focus(window, cx);
                cx.notify();
                return;
            }
            self.close_place_search(window, cx);
            return;
        }
        if let Some(preset_id) = value.strip_prefix("preset:") {
            self.close_place_search(window, cx);
            self.insert_workflow_preset(preset_id, Some(window), cx);
            return;
        }
        let Some(action) = resolve_placeable(value) else {
            self.close_place_search(window, cx);
            return;
        };
        match action {
            PlaceAction::Tool(id) => self.set_tool(id, window, cx),
            PlaceAction::Node(kind) => {
                self.set_tool("node", window, cx);
                self.nodes.pending_custom_node = None;
                self.nodes.tool_mode = NodeToolMode::Place(kind);
                cx.notify();
            }
        }
        self.focus.focus(window, cx);
    }

    pub(super) fn place_search_overlay(
        &self,
        theme: &Theme,
        density: Density,
        stage_size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.place_search.is_open() {
            return None;
        }
        let generation = self.place_search.generation;
        let view = cx.entity();
        let origin = place_search_origin(self, theme, density, stage_size);
        let mut items = placeable_items();
        if !self.ai.plugin_scripts.is_empty() {
            items.push(DropdownItem::group("Python Add-on Scripts"));
            for schema in &self.ai.plugin_scripts {
                let desc = if schema.description.trim().is_empty() {
                    format!("{} · {}", schema.category, schema.plugin_id)
                } else {
                    schema.description.clone()
                };
                items.push(DropdownItem::from(
                    DropdownOption::new(
                        format!("plugin_script:{}", schema.id),
                        schema.title.clone(),
                    )
                    .icon("script")
                    .description(desc),
                ));
            }
        }
        if !self.ai.plugin_objects.is_empty() {
            items.push(DropdownItem::group("Python Add-on Objects"));
            for schema in &self.ai.plugin_objects {
                let desc = if schema.description.trim().is_empty() {
                    format!("{} · {}", schema.category, schema.plugin_id)
                } else {
                    schema.description.clone()
                };
                items.push(DropdownItem::from(
                    DropdownOption::new(
                        format!("plugin_obj:{}", schema.type_id),
                        schema.title.clone(),
                    )
                    .icon("puzzle")
                    .description(desc),
                ));
            }
        }
        if !self.ai.plugin_nodes.is_empty() {
            items.push(DropdownItem::group("Python Add-on Nodes"));
            for schema in &self.ai.plugin_nodes {
                let desc = if schema.description.trim().is_empty() {
                    format!("{} · {}", schema.category, schema.plugin_id)
                } else {
                    schema.description.clone()
                };
                items.push(DropdownItem::from(
                    DropdownOption::new(
                        format!("plugin:{}", schema.type_id),
                        schema.title.clone(),
                    )
                    .icon("plug")
                    .description(desc),
                ));
            }
        }
        if !self.ai.models_plugins.presets.is_empty() {
            items.push(DropdownItem::group("Workflow Presets"));
            for preset in &self.ai.models_plugins.presets {
                let desc = match preset.tool_id.as_deref() {
                    Some(t) if !t.is_empty() => {
                        format!("{} node(s) · tool:{t}", preset.node_count)
                    }
                    _ => format!("{} node(s)", preset.node_count),
                };
                items.push(DropdownItem::from(
                    DropdownOption::new(format!("preset:{}", preset.id), preset.name.clone())
                        .icon("wand")
                        .description(desc),
                ));
            }
        }
        let combo = Combobox::from_items(
            SharedString::from(format!("place-search-{generation}")),
            items,
            None,
        )
        .placeholder("Search objects or share code…")
        .empty_text("No matching objects")
        .width(px(MENU_W))
        .max_menu_height(px(MENU_MAX_H))
        .expanded(true)
        .autofocus(true)
        .dynamic_items(share_code_items)
        .on_select({
            let view = view.clone();
            move |value, window, cx| {
                view.update(cx, |this, cx| {
                    this.choose_placeable(value.as_ref(), window, cx)
                });
            }
        })
        .on_cancel({
            let view = view.clone();
            move |window, cx| {
                view.update(cx, |this, cx| this.close_place_search(window, cx));
            }
        })
        .theme(theme.clone())
        .density(density);
        Some(
            div()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, {
                    let view = view.clone();
                    move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| this.close_place_search(window, cx));
                    }
                })
                .on_mouse_down(MouseButton::Right, {
                    let view = view.clone();
                    move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| this.close_place_search(window, cx));
                    }
                })
                .on_mouse_down(MouseButton::Middle, {
                    let view = view.clone();
                    move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| this.close_place_search(window, cx));
                    }
                })
                .child(
                    div()
                        .absolute()
                        .left(origin.x)
                        .top(origin.y)
                        .w(px(MENU_W))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(combo),
                )
                .into_any_element(),
        )
    }
}

fn place_search_origin(
    editor: &Editor,
    theme: &Theme,
    density: Density,
    stage_size: Size<Pixels>,
) -> Point<Pixels> {
    let docked_bar = editor.has_docked_object_bar();
    let assets_open = editor.chrome.assets_open;
    let insets = canvas_safe_insets(theme, density, docked_bar, assets_open, !assets_open, true);
    let safe_w =
        (stage_size.width.as_f32() - insets.left.as_f32() - insets.right.as_f32()).max(0.0);
    let safe_h =
        (stage_size.height.as_f32() - insets.top.as_f32() - insets.bottom.as_f32()).max(0.0);
    let min_x = insets.left.as_f32();
    let min_y = insets.top.as_f32();
    let max_x = (min_x + safe_w - MENU_W).max(min_x);
    let max_y = (min_y + safe_h - 120.0).max(min_y);
    let x = (min_x + (safe_w - MENU_W) * 0.5).clamp(min_x, max_x);
    let y = (min_y + (safe_h * 0.12)).clamp(min_y, max_y);
    point(px(x), px(y))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use duckx_core::ToolKind;

    use super::*;

    fn option_values(items: &[DropdownItem]) -> Vec<String> {
        items
            .iter()
            .filter_map(|item| match item {
                DropdownItem::Option(option) => Some(option.value.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn catalog_lists_every_node_kind_once_and_resolves() {
        let values = option_values(&placeable_items());
        let mut seen = HashSet::new();
        for kind in NodeKind::ALL {
            let value = format!("node:{}", kind.as_str());
            assert_eq!(
                values.iter().filter(|item| item.as_str() == value).count(),
                1,
                "{value} should appear once"
            );
            assert!(seen.insert(value.clone()));
            assert_eq!(resolve_placeable(&value), Some(PlaceAction::Node(kind)));
        }
        assert_eq!(seen.len(), NodeKind::ALL.len());
    }

    #[test]
    fn noise_is_findable_by_pattern_names() {
        let noise = placeable_items().into_iter().find_map(|item| match item {
            DropdownItem::Option(option) if option.value.as_ref() == "node:noise" => Some(option),
            _ => None,
        });
        let noise = noise.expect("noise row");
        let haystack = format!(
            "{} {} {}",
            noise.label,
            noise.value,
            noise.description.as_deref().unwrap_or("")
        )
        .to_ascii_lowercase();
        for word in [
            "noise",
            "perlin",
            "simplex",
            "voronoi",
            "worley",
            "clouds",
            "marble",
            "wood",
            "grunge",
            "white",
            "gaussian",
            "film grain",
            "monochrome",
            "rgb",
        ] {
            assert!(
                haystack.contains(word),
                "{word} should match the noise place-search row"
            );
        }
    }

    #[test]
    fn catalog_resolves_canvas_tools_and_rejects_unknown_ids() {
        let values = option_values(&placeable_items());
        assert!(values.iter().any(|value| value == "tool:rect"));
        assert!(values.iter().any(|value| value == "tool:frame"));
        assert!(values.iter().any(|value| value == "tool:table"));
        assert_eq!(
            resolve_placeable("tool:rect"),
            Some(PlaceAction::Tool("rect"))
        );
        assert_eq!(
            resolve_placeable("tool:todo"),
            Some(PlaceAction::Tool("todo"))
        );
        assert_eq!(ToolKind::from_id("rect"), Some(ToolKind::Rectangle));
        assert_eq!(ToolKind::from_id("frame"), Some(ToolKind::Frame));
        assert_eq!(ToolKind::from_id("table"), None);
        assert!(resolve_placeable("tool:select").is_none());
        assert!(resolve_placeable("tool:link").is_none());
        assert!(resolve_placeable("node:not_a_node").is_none());
        assert!(resolve_placeable("invert").is_none());
    }

    #[test]
    fn live_canvas_tools_round_trip_through_tool_kind() {
        for entry in CANVAS_PLACEABLES {
            if entry.coming_soon {
                assert!(ToolKind::from_id(entry.id).is_none(), "{}", entry.id);
            } else {
                assert!(
                    ToolKind::from_id(entry.id).is_some(),
                    "{} should be a tool",
                    entry.id
                );
            }
        }
    }

    #[test]
    fn shift_a_opens_place_search_and_plain_a_does_not() {
        let plain = gpui::Modifiers::none();
        let shift = gpui::Modifiers {
            shift: true,
            ..plain
        };
        let ctrl_shift = gpui::Modifiers {
            control: true,
            shift: true,
            ..plain
        };
        assert!(is_place_search_shortcut("a", shift));
        assert!(is_place_search_shortcut("A", shift));
        assert!(!is_place_search_shortcut("a", plain));
        assert!(!is_place_search_shortcut("b", shift));
        assert!(!is_place_search_shortcut("a", ctrl_shift));
    }

    #[test]
    fn share_code_items_detects_valid_url_invalid_checksum_and_plain_search() {
        use duckx_core::math::Transform2D;
        use duckx_core::ops::{AddObject, NewObject, OpResult};
        use duckx_core::{
            NodeParams, NodePayload, ShareEncodeOptions, Session, Vec2, encode_nodes_share_code,
        };

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(n1) = session.exec(AddObject {
            name: "TintValue".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Value { value: 4.0 },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };
        let code = encode_nodes_share_code(
            session.document(),
            &[n1],
            ShareEncodeOptions::default(),
        )
        .unwrap()
        .code;

        let url = format!("https://duckx.app/canvas#share={code}");
        let items = share_code_items(&url);
        assert_eq!(items.len(), 2);
        match &items[1] {
            DropdownItem::Option(opt) => {
                assert_eq!(opt.value.as_ref(), format!("share:{url}"));
                assert_eq!(opt.label.as_ref(), "Import 1 node");
                assert!(!opt.disabled);
            }
            other => panic!("expected Option, got {other:?}"),
        }

        // Corrupted checksum should show a disabled Invalid Share Code hint.
        let mut chars: Vec<char> = code.chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == '2' { '3' } else { '2' };
        let bad: String = chars.into_iter().collect();
        let bad_items = share_code_items(&bad);
        assert_eq!(bad_items.len(), 2);
        match &bad_items[1] {
            DropdownItem::Option(opt) => {
                assert_eq!(opt.label.as_ref(), "Invalid Share Code");
                assert!(opt.disabled);
            }
            other => panic!("expected disabled Option, got {other:?}"),
        }

        // Normal object search query yields no share-code items.
        assert!(share_code_items("levels").is_empty());
        assert!(share_code_items("   ").is_empty());
    }
}
