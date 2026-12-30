//! Shared AI Prompt Palette agent & `AI` node execution helpers.
//!
//! Stateless and on-demand: no persistent HTTP client, no background threads,
//! and lazy file reading for [`AiAttachment::File`] strictly inside the
//! worker thread right before issuing a request.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::client::{
    AiReturnedFile, CompleteOptions, ImageInput, complete_vision_with_options,
    complete_with_options, decode_base64, detect_image_mime, generate_image_with_inputs,
    split_think_tags,
};
use super::config::AiConfig;

/// Maximum bytes read from a single [`AiAttachment::File`] attachment.
pub const MAX_ATTACHMENT_BYTES: u64 = 12 * 1024 * 1024;
/// Maximum UTF-8 characters kept from one attached text/code/SVG file.
pub const MAX_ATTACHMENT_TEXT_CHARS: usize = 32_000;

/// Attachment passed into a Prompt Palette or `AI` node request.
#[derive(Clone, Debug)]
pub enum AiAttachment {
    Text {
        label: String,
        content: String,
    },
    Image {
        label: String,
        bytes: Vec<u8>,
        mime: String,
    },
    Svg {
        label: String,
        xml: String,
    },
    /// Resolved lazily on the worker thread immediately before the HTTP request.
    File {
        path: PathBuf,
    },
}

/// Execution scope selected in the Prompt Palette (`Ctrl+Shift+P`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PromptAgentScope {
    /// Choose canvas commands, image/file output, or a generated card automatically.
    #[default]
    Auto,
    /// Strongly prefer returning `duckx_core::Command` JSON batches for Live Bridge.
    CanvasCommands,
    /// Strongly prefer returning content (`text`, `markdown`, `code`, or `svg`) as a new card.
    GenerateCard,
    /// Generate or edit a bitmap image using the configured Image Model (or main model).
    GenerateImage,
    /// Paste or drop Duckx Command JSON directly into Prompt Palette (zero AI provider).
    DirectJson,
}

impl PromptAgentScope {
    pub const ALL: [PromptAgentScope; 5] = [
        Self::Auto,
        Self::CanvasCommands,
        Self::GenerateCard,
        Self::GenerateImage,
        Self::DirectJson,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::CanvasCommands => "commands",
            Self::GenerateCard => "card",
            Self::GenerateImage => "image",
            Self::DirectJson => "json",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::CanvasCommands => "Commands",
            Self::GenerateCard => "Card",
            Self::GenerateImage => "Image",
            Self::DirectJson => "JSON",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "commands" | "canvas" => Some(Self::CanvasCommands),
            "card" | "generate" => Some(Self::GenerateCard),
            "image" | "img" | "generate_image" => Some(Self::GenerateImage),
            "json" | "direct_json" => Some(Self::DirectJson),
            _ => None,
        }
    }
}

/// Parsed response produced by the Prompt Palette agent.
#[derive(Clone, Debug, PartialEq)]
pub enum PromptAgentOutput {
    Commands {
        summary: String,
        commands: Vec<Value>,
    },
    Text {
        summary: String,
        text: String,
    },
    Markdown {
        summary: String,
        markdown: String,
    },
    Code {
        summary: String,
        language: String,
        code: String,
    },
    Svg {
        summary: String,
        svg: String,
    },
    Files {
        summary: String,
        caption: String,
        files: Vec<AiReturnedFile>,
    },
}

impl PromptAgentOutput {
    pub fn summary(&self) -> &str {
        match self {
            Self::Commands { summary, .. }
            | Self::Text { summary, .. }
            | Self::Markdown { summary, .. }
            | Self::Code { summary, .. }
            | Self::Svg { summary, .. }
            | Self::Files { summary, .. } => summary,
        }
    }
}

/// Output mode mirror used by [`run_ai_node_request`] (mirrors `duckx_core::AiOutputMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiNodeOutputMode {
    #[default]
    Auto,
    Text,
    Image,
    Svg,
    Any,
}

/// Result produced by a single [`run_ai_node_request`] invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiNodeRunResult {
    pub text: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
    pub svg_xml: Option<String>,
    pub any_json: Option<String>,
    pub files: Vec<AiReturnedFile>,
    pub thinking: String,
    pub usage: Option<u32>,
}

/// System prompt used when falling back to single-turn multimodal generation
/// on an image-capable model that rejected tool calling.
pub fn build_multimodal_fallback_system_prompt(scope: PromptAgentScope) -> String {
    match scope {
        PromptAgentScope::GenerateImage => {
            "Generate the requested image directly. You may include a short 1-sentence caption if helpful."
                .to_string()
        }
        PromptAgentScope::GenerateCard => {
            "Create the requested content directly (image, SVG, markdown, code, or text)."
                .to_string()
        }
        _ => {
            "If the user asks to generate or edit an image, return the generated image directly with an optional short caption. Otherwise, return SVG, Markdown, code, plain text, or a single JSON object {\"mode\":\"commands\",\"summary\":\"...\",\"commands\":[...]} for canvas edits."
                .to_string()
        }
    }
}

/// Compact, token-efficient system prompt teaching the LLM to respond with
/// `duckx_core::Command` JSON batches or generated canvas cards.
pub fn build_canvas_agent_system_prompt(scope: PromptAgentScope) -> String {
    let mode_rule = match scope {
        PromptAgentScope::Auto | PromptAgentScope::DirectJson => {
            "Choose \"commands\" when the user wants to create, arrange, modify, connect, or delete canvas objects/diagrams/nodes. Choose \"svg\", \"code\", \"markdown\", or \"text\" when generating standalone content."
        }
        PromptAgentScope::CanvasCommands => {
            "Always respond with \"mode\": \"commands\" and a valid \"commands\" array that fulfills the request directly on the canvas."
        }
        PromptAgentScope::GenerateCard => {
            "Always respond with \"mode\": \"text\", \"markdown\", \"code\", \"svg\", or \"file\" to place a single clean card/file on the canvas (do not emit \"commands\")."
        }
        PromptAgentScope::GenerateImage => {
            "If returning image data, respond with \"mode\": \"image\", \"filename\", and \"content_base64\" (or \"data_url\"). Otherwise describe briefly why an image model is needed."
        }
    };

    format!(
        r#"You are the Duckx Canvas live agent. Return ONLY one JSON object (no commentary outside JSON):
{{
  "mode": "commands" | "text" | "markdown" | "code" | "svg" | "file" | "image",
  "summary": "short 2-6 word label",
  "commands": [...],   // required when mode == "commands"
  "content": "...",    // required when mode is text/markdown/code/svg/file (UTF-8)
  "filename": "...",   // optional filename for mode == "file" or "image"
  "mime_type": "...",  // optional MIME type for mode == "file" or "image"
  "content_base64": "...", // base64 bytes for binary mode == "file" or "image"
  "language": "rust"   // optional when mode == "code"
}}
{mode_rule}

IMPORTANT FORMAT RULE:
Every item in "commands" MUST be a flat JSON object with the exact key "cmd" (NEVER wrap it as {{"add_path": {{...}}}} and NEVER use "command", "type", or "action").
Colors are normalized RGBA objects in 0.0..=1.0: {{"r": 1.0, "g": 0.41, "b": 0.71, "a": 1.0}}.
Use "as": "id" and reference "$id" in later commands. Place new root objects near the provided viewport center. For a rect/container/text of size (w, h) centered on viewport center (cx, cy), set x = cx - w/2 and y = cy - h/2.

Commands (every object starts with "cmd"):
- {{"cmd": "add_container", "name": "...", "x": 0, "y": 0, "width": 320, "height": 200, "corner_radius": 12, "fill": rgba}}
- {{"cmd": "add_rect", "name": "...", "x": 0, "y": 0, "width": 160, "height": 80, "corner_radius": 8, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_ellipse", "name": "...", "x": 0, "y": 0, "width": 100, "height": 100, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_polygon", "name": "...", "sides": 6, "x": 0, "y": 0, "width": 100, "height": 100, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_text", "name": "...", "text": "...", "x": 0, "y": 0, "width": 240, "font_size": 18, "color": rgba, "parent_key": "$id"}}
- {{"cmd": "add_line", "name": "...", "from": [0, 0], "to": [100, 0], "stroke": rgba, "stroke_width": 2, "arrow_end": true, "parent_key": "$id"}}
- {{"cmd": "add_path", "name": "...", "d": "M 0 0 C ...", "x": 0, "y": 0, "fill": rgba, "stroke": rgba, "stroke_width": 4, "parent_key": "$id"}}
- {{"cmd": "add_flow", "from": {{"key": "$a"}}, "to": {{"key": "$b"}}, "label": "...", "direction": "forward"}}
- {{"cmd": "add_object", "name": "...", "kind": "markdown", "x": 0, "y": 0, "data": {{"markdown": "...", "filename": "note.md"}}, "parent_key": "$id"}}
- {{"cmd": "add_object", "name": "...", "kind": "code_block", "x": 0, "y": 0, "data": {{"code": "...", "language": "rust", "filename": "snippet.rs"}}, "parent_key": "$id"}}
- {{"cmd": "add_object", "name": "...", "kind": "todo_list", "x": 0, "y": 0, "data": {{"title": "..."}}, "parent_key": "$id"}}
- {{"cmd": "add_node", "name": "...", "kind": "prompt"|"ai"|"color"|"noise"|"levels"|"image_output"|"value"|"output", "x": 0, "y": 0, "params": {{...}}}}
- {{"cmd": "connect_by_keys", "from_key": "$a", "from_socket": "text", "to_key": "$b", "to_socket": "prompt"}}
- {{"cmd": "patch_object", "key": "$a", "patch": {{...}}}}
- {{"cmd": "nudge_by_keys", "keys": ["$a"], "dx": 20, "dy": 0}}
- {{"cmd": "move_by_key", "key": "$a", "x": 100, "y": 50}}
- {{"cmd": "copy_by_keys", "keys": ["$a"]}}
- {{"cmd": "cut_by_keys", "keys": ["$a"]}}
- {{"cmd": "paste", "offset_x": 24, "offset_y": 24, "in_place": false, "as": "p"}}
- {{"cmd": "duplicate_by_keys", "keys": ["$a"], "offset_x": 24, "offset_y": 24, "as": "d"}}
- {{"cmd": "duplicate_nodes_with_wires", "keys": ["$a"], "offset_x": 24, "offset_y": 24, "as": "dn"}}
- {{"cmd": "delete_by_keys", "keys": ["$a"]}}
- {{"cmd": "stack_layout", "keys": ["$a", "$b"], "direction": "row"|"column", "gap": 12, "padding": 16, "container_key": "$c", "fit_container": true}}
- {{"cmd": "place_relative", "key": "$a", "anchor_key": "$b", "relation": "right_of"|"left_of"|"below"|"above"|"inside_center"}}
- {{"cmd": "align_by_keys", "keys": ["$a", "$b"], "align": "left"|"center_h"|"right"|"top"|"center_v"|"bottom"}}
- {{"cmd": "distribute_by_keys", "keys": ["$a", "$b", "$c"], "distribute": "horizontal"|"vertical"}}
- {{"cmd": "rasterize_to_image", "keys": ["$a"], "format": "png", "scale": 2, "replace": false}}

More commands: group_by_keys, ungroup_by_key, make_clipping_mask, release_clipping_mask, reorder_by_keys, pathfinder, make_compound_path, release_compound_path, outline_stroke, set_path_fill_rule, set_transform, set_size, set_parents, rename_by_key, add_image, add_svg, replace_image.

Example response (draw a pink heart path with white stroke):
{{"mode":"commands","summary":"Draw pink heart","commands":[{{"cmd":"add_path","name":"Heart","d":"M 100 175 C 100 175 20 120 20 65 C 20 35 45 15 70 15 C 86 15 96 24 100 35 C 104 24 114 15 130 15 C 155 15 180 35 180 65 C 180 120 100 175 100 175 Z","x":0,"y":0,"fill":{{"r":1.0,"g":0.41,"b":0.71,"a":1.0}},"stroke":{{"r":1.0,"g":1.0,"b":1.0,"a":1.0}},"stroke_width":4}}]}}"#
    )
}

/// OpenAI-compatible function tool definitions exposed to the Prompt Palette
/// live agent loop.
pub fn canvas_agent_tool_definitions() -> Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "inspect_canvas",
                "description": "Inspect the current Duckx Canvas document state, active viewport bounds/center/zoom and visible object count/list ('viewport'), spatial relations, ASCII map, viewport/selection context, lint findings, or clipboard.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["summary", "spatial", "map", "context", "viewport", "lint", "clipboard"],
                            "description": "Inspection view to return. Use 'viewport' to get exact viewport center, bounds, zoom, visible_count, and every object currently visible inside the viewport. Defaults to 'summary'."
                        }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "exec_commands",
                "description": "Execute a batch of flat duckx_core::Command objects atomically on the live canvas (supports copy_by_keys, cut_by_keys, paste, duplicate_by_keys, delete_by_keys, and all create/layout/node commands). Every item MUST be a flat JSON object with the exact key 'cmd' and normalized RGBA colors in 0.0..=1.0.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "summary": {
                            "type": "string",
                            "description": "Short 2-6 word label describing this edit batch."
                        },
                        "commands": {
                            "type": "array",
                            "description": "Array of flat command objects (each starting with 'cmd'). Supports 'as' and '$alias' references.",
                            "items": { "type": "object" }
                        }
                    },
                    "required": ["commands"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "lint_canvas",
                "description": "Run the Duckx Canvas layout/quality linter and return findings (overlaps, clipping, contrast, empty containers).",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "undo",
                "description": "Undo the most recent undoable canvas edit.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "lookup_schema",
                "description": "Look up exact fields, options, and defaults for any Duckx Canvas command or object/node kind on demand (e.g. cmd='pathfinder', cmd='make_clipping_mask', kind='node:rasterize').",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "cmd": {
                            "type": "string",
                            "description": "Exact command name to inspect (e.g. 'pathfinder', 'outline_stroke', 'group_by_keys')."
                        },
                        "kind": {
                            "type": "string",
                            "description": "Object kind or 'node:<kind>' to inspect default payload (e.g. 'markdown', 'node:levels')."
                        },
                        "query": {
                            "type": "string",
                            "description": "Optional substring search across command names and summaries."
                        }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "rasterize_to_image",
                "description": "Rasterize canvas objects (paths, shapes, text, SVGs, groups, containers, comic grids) into a bitmap PNG/JPEG/WebP image object placed directly on the canvas.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "keys": {
                            "type": "array",
                            "description": "Persistent keys or ref selectors (e.g. 'Parent/Child', 'Name') to rasterize.",
                            "items": { "type": "string" }
                        },
                        "format": {
                            "type": "string",
                            "enum": ["png", "jpeg", "webp"],
                            "description": "Output bitmap format. Defaults to 'png'."
                        },
                        "scale": {
                            "type": "number",
                            "description": "Raster scale multiplier (0.25..=8.0). Defaults to 2.0."
                        },
                        "padding": {
                            "type": "number",
                            "description": "Transparent padding in world pixels around bounds. Defaults to 0.0."
                        },
                        "replace": {
                            "type": "boolean",
                            "description": "When true, replace the source objects in place in one undo step; when false, place the image beside them. Defaults to false."
                        },
                        "name": {
                            "type": "string",
                            "description": "Optional name for the created image object."
                        }
                    },
                    "required": ["keys"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "generate_image",
                "description": "Generate or edit a bitmap image using the configured Image Model (or Gemini/OpenRouter image-capable model) and place it directly on the canvas with a Save As button. Always use this tool when the user asks for an illustration, photo, render, or edited image.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "prompt": {
                            "type": "string",
                            "description": "Detailed visual prompt describing the image to generate or edit."
                        },
                        "name": {
                            "type": "string",
                            "description": "Optional filename/object name (e.g. 'sunset_cat.png')."
                        },
                        "reference_keys": {
                            "type": "array",
                            "description": "Optional canvas image object keys to send as visual references for editing/image-to-image.",
                            "items": { "type": "string" }
                        },
                        "model": {
                            "type": "string",
                            "description": "Optional image model ID override."
                        },
                        "x": { "type": "number", "description": "Optional world X center." },
                        "y": { "type": "number", "description": "Optional world Y center." },
                        "width": { "type": "number", "description": "Optional placed width." },
                        "height": { "type": "number", "description": "Optional placed height." }
                    },
                    "required": ["prompt"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "return_file",
                "description": "Return a generated file (SVG, Markdown, code, JSON, HTML, CSV, text, or base64 binary like PDF/PNG/ZIP) to the user in Prompt Palette. Canvas-compatible types (image, svg, markdown, code, text) are placed onto the canvas automatically; all files get a Save As button.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "filename": {
                            "type": "string",
                            "description": "Suggested filename with extension (e.g. 'icon.svg', 'report.md', 'data.json', 'chart.png')."
                        },
                        "mime_type": {
                            "type": "string",
                            "description": "Optional MIME type (e.g. 'image/svg+xml', 'text/markdown', 'application/json', 'image/png')."
                        },
                        "content": {
                            "type": "string",
                            "description": "UTF-8 file content for text/SVG/Markdown/code/JSON files."
                        },
                        "content_base64": {
                            "type": "string",
                            "description": "Base64-encoded bytes for binary files (images, PDFs, audio, zip, etc.)."
                        },
                        "summary": {
                            "type": "string",
                            "description": "Short 2-6 word label."
                        },
                        "x": { "type": "number", "description": "Optional world X position." },
                        "y": { "type": "number", "description": "Optional world Y position." },
                        "width": { "type": "number", "description": "Optional placed width." },
                        "height": { "type": "number", "description": "Optional placed height." }
                    },
                    "required": ["filename"],
                    "additionalProperties": false
                }
            }
        }
    ])
}

/// System prompt for the multi-turn tool-calling canvas agent.
pub fn build_tool_agent_system_prompt(scope: PromptAgentScope) -> String {
    let scope_note = match scope {
        PromptAgentScope::Auto | PromptAgentScope::DirectJson => {
            "Use tools to inspect or edit the canvas when the user wants objects, drawings, layouts, or nodes created/changed. Otherwise answer directly or place a generated card."
        }
        PromptAgentScope::CanvasCommands => {
            "Always fulfill the request on the canvas by calling exec_commands (and inspect_canvas / lint_canvas when helpful)."
        }
        PromptAgentScope::GenerateCard => {
            "Return a single generated card JSON object or call return_file without mutating existing objects."
        }
        PromptAgentScope::GenerateImage => {
            "Call generate_image to produce the requested image, then reply with a concise 1-sentence caption."
        }
    };

    format!(
        r#"You are the Duckx Canvas live agent with direct tool access.
{scope_note}

Workflow:
1. Call `inspect_canvas` (use `mode: "viewport"` to see exact viewport bounds, center, zoom, `visible_count`, and every object inside the viewport) if you need to see existing objects, positions, or selection.
2. Call `exec_commands` for vector shapes, text, layouts, and node graphs; call `generate_image` when generating or editing bitmap images; call `return_file` when returning standalone files (SVG, Markdown, code, JSON, HTML, PDF, binary, etc.).
3. If a command or tool fails, read the returned error and retry with fixed input. Never fabricate `add_image` file paths and NEVER claim success unless the tool returned `ok: true`.
4. Review the returned `observation` / `critique` (or call `lint_canvas`). Use `exec_commands` or `undo` if anything needs fixing.
5. Once done, reply with a concise 1-sentence summary of what you actually created or returned.

IMPORTANT FORMAT RULE for `exec_commands.commands`:
Every item MUST be a flat JSON object with the exact key "cmd" (NEVER wrap it as {{"add_path": {{...}}}} and NEVER use "command", "type", or "action").
Colors are normalized RGBA objects in 0.0..=1.0: {{"r": 1.0, "g": 0.41, "b": 0.71, "a": 1.0}}.
Use "as": "id" and reference "$id" in later commands. Place new root objects near the provided viewport center. For a rect/container/text of size (w, h) centered on viewport center (cx, cy), set x = cx - w/2 and y = cy - h/2.

Common commands:
- {{"cmd": "add_container", "name": "...", "x": 0, "y": 0, "width": 320, "height": 200, "corner_radius": 12, "fill": rgba}}
- {{"cmd": "add_rect", "name": "...", "x": 0, "y": 0, "width": 160, "height": 80, "corner_radius": 8, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_ellipse", "name": "...", "x": 0, "y": 0, "width": 100, "height": 100, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_polygon", "name": "...", "sides": 6, "x": 0, "y": 0, "width": 100, "height": 100, "fill": rgba, "stroke": rgba, "stroke_width": 2, "parent_key": "$id"}}
- {{"cmd": "add_text", "name": "...", "text": "...", "x": 0, "y": 0, "width": 240, "font_size": 18, "color": rgba, "parent_key": "$id"}}
- {{"cmd": "add_line", "name": "...", "from": [0, 0], "to": [100, 0], "stroke": rgba, "stroke_width": 2, "arrow_end": true, "parent_key": "$id"}}
- {{"cmd": "add_path", "name": "...", "d": "M 0 0 C ...", "x": 0, "y": 0, "fill": rgba, "stroke": rgba, "stroke_width": 4, "parent_key": "$id"}}
- {{"cmd": "add_flow", "from": {{"key": "$a"}}, "to": {{"key": "$b"}}, "label": "...", "direction": "forward"}}
- {{"cmd": "add_object", "name": "...", "kind": "markdown", "x": 0, "y": 0, "data": {{"markdown": "...", "filename": "note.md"}}, "parent_key": "$id"}}
- {{"cmd": "add_object", "name": "...", "kind": "code_block", "x": 0, "y": 0, "data": {{"code": "...", "language": "rust", "filename": "snippet.rs"}}, "parent_key": "$id"}}
- {{"cmd": "add_object", "name": "...", "kind": "todo_list", "x": 0, "y": 0, "data": {{"title": "..."}}, "parent_key": "$id"}}
- {{"cmd": "add_node", "name": "...", "kind": "prompt"|"ai"|"color"|"noise"|"levels"|"image_output"|"value"|"output", "x": 0, "y": 0, "params": {{...}}}}
- {{"cmd": "connect_by_keys", "from_key": "$a", "from_socket": "text", "to_key": "$b", "to_socket": "prompt"}}
- {{"cmd": "patch_object", "key": "$a", "patch": {{...}}}}
- {{"cmd": "nudge_by_keys", "keys": ["$a"], "dx": 20, "dy": 0}}
- {{"cmd": "move_by_key", "key": "$a", "x": 100, "y": 50}}
- {{"cmd": "copy_by_keys", "keys": ["$a"]}}
- {{"cmd": "cut_by_keys", "keys": ["$a"]}}
- {{"cmd": "paste", "offset_x": 24, "offset_y": 24, "in_place": false, "as": "p"}}
- {{"cmd": "duplicate_by_keys", "keys": ["$a"], "offset_x": 24, "offset_y": 24, "as": "d"}}
- {{"cmd": "duplicate_nodes_with_wires", "keys": ["$a"], "offset_x": 24, "offset_y": 24, "as": "dn"}}
- {{"cmd": "delete_by_keys", "keys": ["$a"]}}
- {{"cmd": "stack_layout", "keys": ["$a", "$b"], "direction": "row"|"column", "gap": 12, "padding": 16, "container_key": "$c", "fit_container": true}}
- {{"cmd": "place_relative", "key": "$a", "anchor_key": "$b", "relation": "right_of"|"left_of"|"below"|"above"|"inside_center"}}
- {{"cmd": "align_by_keys", "keys": ["$a", "$b"], "align": "left"|"center_h"|"right"|"top"|"center_v"|"bottom"}}
- {{"cmd": "distribute_by_keys", "keys": ["$a", "$b", "$c"], "distribute": "horizontal"|"vertical"}}

More commands (call `lookup_schema` for exact fields before refusing any request):
group_by_keys, ungroup_by_key, make_clipping_mask, release_clipping_mask, reorder_by_keys, pathfinder, make_compound_path, release_compound_path, outline_stroke, set_path_fill_rule, set_transform, set_size, set_parents, rename_by_key, add_image, add_svg, replace_image, rasterize_to_image.
Never refuse a canvas operation before checking `lookup_schema` or `rasterize_to_image`."#
    )
}

fn extract_svg_block(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = lower.find("<svg")?;
    let end_rel = lower[start..].find("</svg>")?;
    let end = start + end_rel + "</svg>".len();
    Some(text[start..end].trim().to_string())
}

fn extract_fenced_block(text: &str) -> Option<(String, String)> {
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after_open = &rest[open + 3..];
        let nl = after_open.find('\n')?;
        let lang = after_open[..nl].trim().to_ascii_lowercase();
        let body_start = &after_open[nl + 1..];
        if let Some(close) = body_start.find("```") {
            let body = body_start[..close].trim().to_string();
            return Some((lang, body));
        }
        rest = after_open;
    }
    None
}

fn looks_like_markdown(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().take(20).collect();
    lines.iter().any(|l| {
        let t = l.trim_start();
        t.starts_with("# ")
            || t.starts_with("## ")
            || t.starts_with("### ")
            || t.starts_with("- ")
            || t.starts_with("* ")
            || (t.len() > 2 && t.starts_with(|c: char| c.is_ascii_digit()) && t.contains(". "))
            || t.contains("**")
    })
}

fn to_snake_case(raw: &str) -> String {
    let trimmed = raw.trim().replace('-', "_");
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut prev_lower_or_digit = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_uppercase() {
            if prev_lower_or_digit {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else {
            out.push(ch);
            prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        }
    }
    out
}

fn rgba_value(r: f32, g: f32, b: f32, a: f32) -> Value {
    serde_json::json!({
        "r": r.clamp(0.0, 1.0),
        "g": g.clamp(0.0, 1.0),
        "b": b.clamp(0.0, 1.0),
        "a": a.clamp(0.0, 1.0),
    })
}

fn parse_hex_rgba(hex: &str) -> Option<Value> {
    let h = hex.strip_prefix('#')?;
    let nibble = |b: u8| -> Option<f32> {
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        Some(f32::from(v * 17) / 255.0)
    };
    let byte = |pair: &str| -> Option<f32> {
        u8::from_str_radix(pair, 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    match h.len() {
        3 => {
            let b = h.as_bytes();
            Some(rgba_value(nibble(b[0])?, nibble(b[1])?, nibble(b[2])?, 1.0))
        }
        4 => {
            let b = h.as_bytes();
            Some(rgba_value(
                nibble(b[0])?,
                nibble(b[1])?,
                nibble(b[2])?,
                nibble(b[3])?,
            ))
        }
        6 => Some(rgba_value(byte(&h[0..2])?, byte(&h[2..4])?, byte(&h[4..6])?, 1.0)),
        8 => Some(rgba_value(
            byte(&h[0..2])?,
            byte(&h[2..4])?,
            byte(&h[4..6])?,
            byte(&h[6..8])?,
        )),
        _ => None,
    }
}

fn parse_css_rgb_fn(raw: &str) -> Option<Value> {
    let lower = raw.trim().to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split([',', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let mut r: f32 = parts[0].parse().ok()?;
    let mut g: f32 = parts[1].parse().ok()?;
    let mut b: f32 = parts[2].parse().ok()?;
    let mut a: f32 = parts.get(3).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    if r > 1.0 || g > 1.0 || b > 1.0 {
        r /= 255.0;
        g /= 255.0;
        b /= 255.0;
    }
    if a > 1.0 {
        a /= 255.0;
    }
    Some(rgba_value(r, g, b, a))
}

fn parse_named_color(name: &str) -> Option<Value> {
    let hex = match name.trim().to_ascii_lowercase().as_str() {
        "white" => "#ffffff",
        "black" => "#000000",
        "red" => "#ef4444",
        "green" => "#22c55e",
        "blue" => "#3b82f6",
        "yellow" => "#facc15",
        "orange" => "#f97316",
        "purple" => "#a855f7",
        "pink" => "#ff69b4",
        "hotpink" => "#ff69b4",
        "cyan" => "#06b6d4",
        "gray" | "grey" => "#9ca3af",
        "magenta" => "#d946ef",
        "gold" => "#eab308",
        "teal" => "#14b8a6",
        "indigo" => "#6366f1",
        "coral" => "#fb7185",
        "navy" => "#1e3a8a",
        "lime" => "#84cc16",
        "brown" => "#92400e",
        "silver" => "#cbd5e1",
        _ => return None,
    };
    parse_hex_rgba(hex)
}

fn normalize_color_value(val: Value) -> Value {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("transparent") {
                return Value::Null;
            }
            if let Some(c) = parse_hex_rgba(trimmed)
                .or_else(|| parse_css_rgb_fn(trimmed))
                .or_else(|| parse_named_color(trimmed))
            {
                return c;
            }
            Value::String(s)
        }
        Value::Object(mut map) => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str)
                && matches!(
                    kind,
                    "linear" | "radial" | "conic" | "diamond" | "freeform"
                )
            {
                if let Some(Value::Array(stops)) = map.get_mut("stops") {
                    for stop in stops.iter_mut() {
                        if let Some(stop_obj) = stop.as_object_mut()
                            && let Some(col) = stop_obj.remove("color")
                        {
                            stop_obj.insert("color".to_string(), normalize_color_value(col));
                        }
                    }
                }
                return Value::Object(map);
            }
            if map.contains_key("r") && map.contains_key("g") && map.contains_key("b") {
                let mut r = map.get("r").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let mut g = map.get("g").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let mut b = map.get("b").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let mut a = map.get("a").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                if r > 1.0 || g > 1.0 || b > 1.0 {
                    r /= 255.0;
                    g /= 255.0;
                    b /= 255.0;
                }
                if a > 1.0 {
                    a /= 255.0;
                }
                return rgba_value(r, g, b, a);
            }
            Value::Object(map)
        }
        other => other,
    }
}

fn alias_missing_string_field(
    map: &mut serde_json::Map<String, Value>,
    canonical: &str,
    aliases: &[&str],
) {
    if map.contains_key(canonical) {
        for alias in aliases {
            map.remove(*alias);
        }
        return;
    }
    for alias in aliases {
        if let Some(v) = map.remove(*alias) {
            map.insert(canonical.to_string(), v);
            break;
        }
    }
}

fn document_block_kind(kind: &str) -> Option<&'static str> {
    match duckx_core::canonical_kind_name(kind.trim()) {
        "markdown" | "md" => Some("markdown"),
        "code_block" => Some("code_block"),
        _ => None,
    }
}

fn normalize_document_block_data(kind: &str, data: &mut serde_json::Map<String, Value>) {
    match document_block_kind(kind) {
        Some("markdown") => alias_missing_string_field(data, "markdown", &["content", "text"]),
        Some("code_block") => alias_missing_string_field(data, "code", &["content", "text"]),
        _ => {}
    }
}

fn take_first_present(map: &mut serde_json::Map<String, Value>, keys: &[&str]) -> Option<Value> {
    for key in keys {
        if let Some(v) = map.remove(*key) {
            return Some(v);
        }
    }
    None
}

fn normalize_document_block_add_object(map: &mut serde_json::Map<String, Value>) {
    let kind = map
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(block_kind) = document_block_kind(&kind) else {
        return;
    };

    let canonical_field = if block_kind == "markdown" {
        "markdown"
    } else {
        "code"
    };
    let lifted_body = take_first_present(map, &[canonical_field, "content", "text"]);
    let lifted_filename = map.remove("filename");
    let lifted_language = if block_kind == "code_block" {
        map.remove("language")
    } else {
        None
    };

    let data = map
        .entry("data".to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if data.is_null() {
        *data = Value::Object(serde_json::Map::new());
    }
    let Some(data_map) = data.as_object_mut() else {
        return;
    };

    if !data_map.contains_key(canonical_field)
        && let Some(v) = lifted_body
    {
        data_map.insert(canonical_field.to_string(), v);
    }
    if !data_map.contains_key("filename")
        && let Some(v) = lifted_filename
    {
        data_map.insert("filename".to_string(), v);
    }
    if block_kind == "code_block"
        && !data_map.contains_key("language")
        && let Some(v) = lifted_language
    {
        data_map.insert("language".to_string(), v);
    }
    normalize_document_block_data(&kind, data_map);
}

fn normalize_document_block_patch(patch: &mut serde_json::Map<String, Value>) {
    if patch.contains_key("code") || patch.contains_key("language") {
        alias_missing_string_field(patch, "code", &["content"]);
        return;
    }
    if patch.contains_key("markdown")
        || patch.contains_key("preview")
        || patch.contains_key("content")
    {
        alias_missing_string_field(patch, "markdown", &["content"]);
    }
}

fn normalize_color_fields(map: &mut serde_json::Map<String, Value>) {
    for key in ["fill", "stroke", "color", "background"] {
        if let Some(val) = map.remove(key) {
            map.insert(key.to_string(), normalize_color_value(val));
        }
    }
}

fn default_name_for_cmd(cmd: &str) -> Option<&'static str> {
    match cmd {
        "add_path" => Some("Path"),
        "add_rect" => Some("Rectangle"),
        "add_ellipse" => Some("Ellipse"),
        "add_polygon" => Some("Polygon"),
        "add_text" => Some("Text"),
        "add_line" => Some("Line"),
        "add_container" | "add_frame" => Some("Container"),
        "add_object" => Some("Object"),
        "add_node" => Some("Node"),
        _ => None,
    }
}

/// Normalizes common LLM JSON mistakes into valid `duckx_core::Command` shapes
/// (unwrapping externally-tagged `{ "<cmd>": { ... } }`, promoting alternate
/// discriminator keys, flattening nested `args`, normalizing hex/named/0..255
/// colors, filling missing default `name`, and applying common field aliases).
pub fn normalize_ai_command(value: Value) -> Value {
    let Value::Object(mut map) = value else {
        return value;
    };

    // 1. Externally-tagged unwrap: { "add_path": { ... } } -> { "cmd": "add_path", ... }
    if !map.contains_key("cmd")
        && map.len() == 1
        && let Some((k, Value::Object(inner))) = map.iter().next().map(|(k, v)| (k.clone(), v.clone()))
    {
        map = inner;
        map.insert("cmd".to_string(), Value::String(to_snake_case(&k)));
    }

    // 2. Discriminator normalization.
    if !map.contains_key("cmd") {
        for alt in ["command", "action", "op", "tool", "type"] {
            if let Some(Value::String(name)) = map.remove(alt) {
                map.insert("cmd".to_string(), Value::String(to_snake_case(&name)));
                break;
            }
        }
    } else if let Some(Value::String(name)) = map.get("cmd").cloned() {
        map.insert("cmd".to_string(), Value::String(to_snake_case(&name)));
    }

    let raw_cmd = map
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let canonical_cmd = match raw_cmd.as_str() {
        "update_object" | "update" | "patch" => "patch_object",
        "move_objects" | "nudge" | "nudge_objects" => "nudge_by_keys",
        "copy" | "copy_objects" => "copy_by_keys",
        "cut" | "cut_objects" => "cut_by_keys",
        "paste_objects" => "paste",
        "duplicate" | "duplicate_objects" | "clone" | "clone_by_keys" => "duplicate_by_keys",
        "delete" | "delete_objects" | "remove" | "remove_by_keys" => "delete_by_keys",
        "rasterize" | "rasterize_objects" => "rasterize_to_image",
        other => other,
    };
    if canonical_cmd != raw_cmd {
        map.insert("cmd".to_string(), Value::String(canonical_cmd.to_string()));
    }
    let cmd = canonical_cmd.to_string();

    // 3. Flatten nested args/arguments (and params except on add_node).
    let nested_keys: &[&str] = if cmd == "add_node" {
        &["args", "arguments"]
    } else {
        &["args", "arguments", "params"]
    };
    for nested in nested_keys {
        if let Some(Value::Object(inner)) = map.remove(*nested) {
            for (k, v) in inner {
                map.entry(k).or_insert(v);
            }
        }
    }

    // 4. Color / paint normalization.
    normalize_color_fields(&mut map);
    if cmd == "patch_object"
        && let Some(Value::Object(patch)) = map.get_mut("patch")
    {
        normalize_color_fields(patch);
    }

    // 5. Missing name defaults & common field aliases.
    if let Some(def_name) = default_name_for_cmd(&cmd) {
        let needs_name = match map.get("name") {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.trim().is_empty(),
            _ => false,
        };
        if needs_name {
            map.insert("name".to_string(), Value::String(def_name.to_string()));
        }
    }
    match cmd.as_str() {
        "add_path" => {
            if !map.contains_key("d") {
                for alias in ["path", "svg_d", "path_d"] {
                    if let Some(v) = map.remove(alias) {
                        map.insert("d".to_string(), v);
                        break;
                    }
                }
            }
        }
        "add_text" => {
            if !map.contains_key("text")
                && let Some(v) = map.remove("content")
            {
                map.insert("text".to_string(), v);
            }
        }
        "add_object" => {
            normalize_document_block_add_object(&mut map);
        }
        "patch_object" => {
            if let Some(Value::Object(patch)) = map.get_mut("patch") {
                normalize_document_block_patch(patch);
            }
        }
        "add_rect" | "add_container" | "add_frame" => {
            if !map.contains_key("corner_radius")
                && let Some(v) = map.remove("radius")
            {
                map.insert("corner_radius".to_string(), v);
            }
        }
        "copy_by_keys"
        | "cut_by_keys"
        | "duplicate_by_keys"
        | "duplicate_nodes_with_wires"
        | "delete_by_keys"
        | "nudge_by_keys"
        | "rasterize_to_image" => {
            if !map.contains_key("keys")
                && let Some(Value::String(single_key)) = map.remove("key")
            {
                map.insert("keys".to_string(), Value::Array(vec![Value::String(single_key)]));
            }
        }
        _ => {}
    }

    Value::Object(map)
}

/// Builds a compact single-turn self-correction prompt when an AI command batch
/// fails JSON deserialization or execution.
pub fn build_command_repair_prompt(
    original_request: &str,
    bad_commands: &[Value],
    error_msg: &str,
) -> String {
    let raw_json = serde_json::to_string(bad_commands).unwrap_or_else(|_| "[]".to_string());
    let truncated = truncate_chars(&raw_json, 4_000);
    format!(
        "Your previous Duckx Canvas command batch failed.\n\
Error: {error_msg}\n\
Previous commands JSON: {truncated}\n\
Original user request: {original_request}\n\n\
Fix the JSON so every item in \"commands\" is a flat object starting with \"cmd\", all required fields are present, and colors are normalized RGBA (0.0..=1.0). Return ONLY one JSON object: {{\"mode\":\"commands\",\"summary\":\"...\",\"commands\":[...]}}."
    )
}

/// Normalizes every entry in an AI command batch via [`normalize_ai_command`].
pub fn normalize_ai_command_batch(commands: Vec<Value>) -> Vec<Value> {
    commands.into_iter().map(normalize_ai_command).collect()
}

fn looks_like_command_item(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    if obj.contains_key("cmd")
        || obj.contains_key("command")
        || obj.contains_key("action")
        || obj.contains_key("op")
        || obj.contains_key("tool")
        || obj.contains_key("type")
    {
        return true;
    }
    obj.len() == 1 && obj.values().next().is_some_and(Value::is_object)
}

fn parse_json_envelope(val: &Value) -> Option<PromptAgentOutput> {
    if let Some(arr) = val.as_array()
        && !arr.is_empty()
        && arr.iter().all(looks_like_command_item)
    {
        return Some(PromptAgentOutput::Commands {
            summary: format!("AI ({} steps)", arr.len()),
            commands: normalize_ai_command_batch(arr.clone()),
        });
    }
    let obj = val.as_object()?;
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("AI Response")
        .to_string();
    let mode = obj
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if (mode == "commands" || mode.is_empty())
        && let Some(cmds) = obj.get("commands").and_then(Value::as_array)
        && !cmds.is_empty()
    {
        return Some(PromptAgentOutput::Commands {
            summary,
            commands: normalize_ai_command_batch(cmds.clone()),
        });
    }

    let content = obj
        .get("content")
        .or_else(|| obj.get("text"))
        .or_else(|| obj.get("svg"))
        .or_else(|| obj.get("code"))
        .or_else(|| obj.get("markdown"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let language = obj
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("text")
        .trim()
        .to_string();

    match mode.as_str() {
        "svg" => {
            let svg = extract_svg_block(&content).unwrap_or(content);
            Some(PromptAgentOutput::Svg { summary, svg })
        }
        "code" => Some(PromptAgentOutput::Code {
            summary,
            language: if language.is_empty() {
                "text".to_string()
            } else {
                language
            },
            code: content,
        }),
        "markdown" => Some(PromptAgentOutput::Markdown {
            summary,
            markdown: content,
        }),
        "text" => Some(PromptAgentOutput::Text {
            summary,
            text: content,
        }),
        "file" | "image" => {
            let filename = obj
                .get("filename")
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let mime_hint = obj
                .get("mime_type")
                .or_else(|| obj.get("mimeType"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let b64_field = obj
                .get("content_base64")
                .or_else(|| obj.get("bytes_base64"))
                .or_else(|| obj.get("data_base64"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let data_url_field = obj
                .get("data_url")
                .or_else(|| obj.get("url"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| s.starts_with("data:"));
            let decoded = if let Some(url) = data_url_field
                && let Some((meta, after)) = url.strip_prefix("data:").and_then(|r| r.split_once(";base64,"))
                && let Ok(bytes) = decode_base64(after)
                && !bytes.is_empty()
            {
                let m = mime_hint.unwrap_or_else(|| {
                    meta.split(';')
                        .next()
                        .unwrap_or("application/octet-stream")
                        .trim()
                        .to_string()
                });
                Some((m, bytes))
            } else if let Some(b64) = b64_field
                && let Ok(bytes) = decode_base64(b64)
                && !bytes.is_empty()
            {
                let m = mime_hint.unwrap_or_else(|| {
                    if mode == "image" {
                        detect_image_mime(&bytes).to_string()
                    } else {
                        "application/octet-stream".to_string()
                    }
                });
                Some((m, bytes))
            } else if mode == "file" && !content.is_empty() {
                let m = mime_hint.unwrap_or_else(|| "text/plain".to_string());
                Some((m, content.into_bytes()))
            } else {
                None
            };
            let (mime_type, bytes) = decoded?;
            let caption = obj
                .get("caption")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            Some(PromptAgentOutput::Files {
                summary,
                caption,
                files: vec![AiReturnedFile {
                    name: filename,
                    mime_type,
                    bytes,
                }],
            })
        }
        _ => None,
    }
}

/// Parses a raw LLM reply into a structured [`PromptAgentOutput`].
pub fn parse_prompt_agent_response(raw: &str) -> PromptAgentOutput {
    let (visible, _thinking) = split_think_tags(raw);
    let trimmed = visible.trim();

    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(parsed) = parse_json_envelope(&val)
    {
        return parsed;
    }

    if let Some((lang, body)) = extract_fenced_block(trimmed) {
        if (lang == "json" || lang.is_empty())
            && let Ok(val) = serde_json::from_str::<Value>(&body)
            && let Some(parsed) = parse_json_envelope(&val)
        {
            return parsed;
        }
        if (lang == "svg" || lang == "xml")
            && let Some(svg) = extract_svg_block(&body)
        {
            return PromptAgentOutput::Svg {
                summary: "AI SVG".to_string(),
                svg,
            };
        }
        if !lang.is_empty() && lang != "markdown" && lang != "md" && lang != "text" {
            return PromptAgentOutput::Code {
                summary: format!("AI {lang}"),
                language: lang,
                code: body,
            };
        }
    }

    if let Some(svg) = extract_svg_block(trimmed) {
        return PromptAgentOutput::Svg {
            summary: "AI SVG".to_string(),
            svg,
        };
    }

    if looks_like_markdown(trimmed) {
        return PromptAgentOutput::Markdown {
            summary: "AI Note".to_string(),
            markdown: trimmed.to_string(),
        };
    }

    PromptAgentOutput::Text {
        summary: "AI Text".to_string(),
        text: trimmed.to_string(),
    }
}

fn validate_direct_command(normalized: &Value) -> Result<(), String> {
    if normalized.get("cmd").and_then(Value::as_str) == Some("rasterize_to_image") {
        return Ok(());
    }
    serde_json::from_value::<duckx_core::Command>(normalized.clone())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn format_json_syntax_error(err: &serde_json::Error) -> String {
    if err.is_eof() {
        format!(
            "Invalid JSON (line {}, col {}): {err} — JSON appears truncated.",
            err.line(),
            err.column()
        )
    } else {
        format!("Invalid JSON (line {}, col {}): {err}", err.line(), err.column())
    }
}

const MAX_DIRECT_JSON_BYTES: usize = 4 * 1024 * 1024;

/// Strictly parses direct Duckx Canvas JSON pasted or dropped into Prompt
/// Palette (JSON mode) and returns an actionable error message on failure.
pub fn parse_direct_agent_json_detailed(raw: &str) -> Result<PromptAgentOutput, String> {
    if raw.len() > MAX_DIRECT_JSON_BYTES {
        return Err(format!(
            "JSON exceeds {} MB limit.",
            MAX_DIRECT_JSON_BYTES / (1024 * 1024)
        ));
    }
    let (visible, _thinking) = split_think_tags(raw);
    let trimmed = visible.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("Input is empty.".to_string());
    }

    let candidate = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        trimmed.to_string()
    } else if let Some((lang, body)) = extract_fenced_block(trimmed)
        && (lang.is_empty() || lang == "json")
    {
        body
    } else if let Some(s) = trimmed.find('{') {
        if let Some(e) = trimmed.rfind('}').filter(|&e| e > s) {
            trimmed[s..=e].to_string()
        } else {
            // No closing brace — pass through so serde_json reports exact EOF line/col.
            trimmed[s..].to_string()
        }
    } else if let Some(s) = trimmed.find('[') {
        if let Some(e) = trimmed.rfind(']').filter(|&e| e > s) {
            trimmed[s..=e].to_string()
        } else {
            trimmed[s..].to_string()
        }
    } else {
        return Err("Input does not contain a JSON object or array.".to_string());
    };

    let val: Value =
        serde_json::from_str(&candidate).map_err(|err| format_json_syntax_error(&err))?;

    if let Some(arr) = val.as_array() {
        if arr.is_empty() {
            return Err("JSON command array is empty.".to_string());
        }
        let commands = normalize_ai_command_batch(arr.clone());
        for (i, cmd) in commands.iter().enumerate() {
            let has_cmd = cmd
                .get("cmd")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_cmd {
                return Err(format!(
                    "Command at index {i} is missing required string field \"cmd\"."
                ));
            }
            if let Err(err) = validate_direct_command(cmd) {
                return Err(format!("Invalid command at index {i}: {err}"));
            }
        }
        return Ok(PromptAgentOutput::Commands {
            summary: format!("JSON ({} steps)", commands.len()),
            commands,
        });
    }

    let Some(obj) = val.as_object() else {
        return Err(
            "JSON is not a Duckx Canvas command batch (expected {\"mode\":\"commands\",\"commands\":[...]} or a command object/array)."
                .to_string(),
        );
    };
    let has_explicit_commands = obj.get("commands").is_some_and(Value::is_array);
    let declared_mode = obj
        .get("mode")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    let has_explicit_card_mode = matches!(
        declared_mode.as_deref(),
        Some("svg" | "code" | "markdown" | "text" | "file" | "image")
    );

    if has_explicit_commands {
        let raw_cmds = obj
            .get("commands")
            .and_then(Value::as_array)
            .expect("checked above");
        if raw_cmds.is_empty() {
            return Err("JSON \"commands\" array is empty.".to_string());
        }
        let summary = obj
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("JSON Response")
            .to_string();
        let commands = normalize_ai_command_batch(raw_cmds.clone());
        for (i, cmd) in commands.iter().enumerate() {
            let has_cmd = cmd
                .get("cmd")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_cmd {
                return Err(format!(
                    "Command at index {i} is missing required string field \"cmd\"."
                ));
            }
        }
        return Ok(PromptAgentOutput::Commands { summary, commands });
    }

    if has_explicit_card_mode {
        if let Some(output) = parse_json_envelope(&val) {
            return match output {
                PromptAgentOutput::Svg { summary, svg } if !svg.trim().is_empty() => {
                    Ok(PromptAgentOutput::Svg { summary, svg })
                }
                PromptAgentOutput::Code {
                    summary,
                    language,
                    code,
                } if !code.trim().is_empty() => Ok(PromptAgentOutput::Code {
                    summary,
                    language,
                    code,
                }),
                PromptAgentOutput::Markdown { summary, markdown }
                    if !markdown.trim().is_empty() =>
                {
                    Ok(PromptAgentOutput::Markdown { summary, markdown })
                }
                PromptAgentOutput::Text { summary, text } if !text.trim().is_empty() => {
                    Ok(PromptAgentOutput::Text { summary, text })
                }
                PromptAgentOutput::Files {
                    summary,
                    caption,
                    files,
                } if !files.is_empty() => Ok(PromptAgentOutput::Files {
                    summary,
                    caption,
                    files,
                }),
                _ => Err("JSON card envelope is missing non-empty \"content\".".to_string()),
            };
        }
        return Err("JSON card envelope is missing non-empty \"content\".".to_string());
    }

    if !looks_like_command_item(&val) {
        return Err(
            "JSON is not a Duckx Canvas command batch (expected {\"mode\":\"commands\",\"commands\":[...]} or a command object/array)."
                .to_string(),
        );
    }
    let normalized = normalize_ai_command(val);
    if let Err(err) = validate_direct_command(&normalized) {
        return Err(format!("Invalid command: {err}"));
    }
    let Some(cmd) = normalized
        .get("cmd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return Err("Command is missing required string field \"cmd\".".to_string());
    };
    Ok(PromptAgentOutput::Commands {
        summary: format!("JSON ({cmd})"),
        commands: vec![normalized],
    })
}

/// Fast-reject wrapper over [`parse_direct_agent_json_detailed`] for render-time
/// preview in Prompt Palette (JSON mode).
pub fn try_parse_direct_agent_json(raw: &str) -> Option<PromptAgentOutput> {
    if raw.len() > MAX_DIRECT_JSON_BYTES {
        return None;
    }
    let (visible, _thinking) = split_think_tags(raw);
    let trimmed = visible.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty()
        || (!trimmed.starts_with('{')
            && !trimmed.starts_with('[')
            && !trimmed.contains("```")
            && !trimmed.contains("\"cmd\"")
            && !trimmed.contains("\"commands\""))
    {
        return None;
    }
    parse_direct_agent_json_detailed(raw).ok()
}

/// Builds a concise, copy-ready error feedback message to paste back into a
/// Web AI (ChatGPT, Claude, Gemini) when Duckx Canvas rejects its JSON output.
pub fn build_web_ai_error_feedback(error_msg: &str, raw_input: &str) -> String {
    let err_lower = error_msg.to_ascii_lowercase();
    let mut parts = vec![format!(
        "Duckx Canvas rejected the previous JSON with this error:\n{error_msg}"
    )];
    let is_truncated = err_lower.contains("truncated") || err_lower.contains("eof");
    if is_truncated {
        parts.push(
            "Hint: Your previous response was cut off mid-JSON. Output compact/minified JSON or split into fewer commands so the entire JSON finishes cleanly."
                .to_string(),
        );
    }
    if err_lower.contains("add_image")
        || err_lower.contains("file_path")
        || err_lower.contains("bytes_base64")
        || err_lower.contains("image")
    {
        parts.push(
            "Hint: Never call add_image without a real file_path or bytes_base64, and never patch an 'image' filename via patch_object. To reuse an existing canvas image, reference its key or use duplicate_by_keys."
                .to_string(),
        );
    }
    let raw_trimmed = raw_input.trim();
    if is_truncated && !raw_trimmed.is_empty() {
        let tail_chars: Vec<char> = raw_trimmed.chars().collect();
        let start = tail_chars.len().saturating_sub(200);
        let tail: String = tail_chars[start..].iter().collect();
        parts.push(format!("Tail where it stopped:\n{tail}"));
    }
    parts.push(
        "Please return the complete, fixed JSON inside a single ```json ... ``` code block with flat \"cmd\" objects and valid Duckx Canvas command fields."
            .to_string(),
    );
    parts.join("\n\n")
}

/// Builds a copy-ready system prompt + live canvas context snapshot for Web AI
/// tools (ChatGPT, Claude, Gemini) whose JSON reply can be pasted or dropped
/// directly into Duckx Canvas Prompt Palette.
pub fn build_web_ai_system_prompt(scope: PromptAgentScope, canvas_context: &str) -> String {
    let mut prompt = build_canvas_agent_system_prompt(scope);
    prompt.push_str(
        "\n\nWeb AI Workflow:\n\
- Wrap your JSON response inside a single ```json ... ``` code block with no commentary before or after, so the user gets a 1-click Copy button and can paste it into Duckx Canvas Prompt Palette (JSON mode) to execute atomically via Live Bridge.\n\
- Prefer compact JSON (minimal whitespace) for large batches so the response never truncates mid-JSON.\n\
- Never emit add_image without a real file_path or bytes_base64, and never invent fake patch_object patches like {\"image\": \"foo.jpg\"} — reference existing canvas objects by their key or duplicate_by_keys.\n\
- For node workflows, use real Duckx node kinds (prompt, ai, image_output, color, noise, levels, value, output) connected via connect_by_keys rather than inventing custom loader parameters.",
    );
    let ctx = canvas_context.trim();
    if !ctx.is_empty() {
        prompt.push_str("\n\nCurrent Canvas Snapshot:\n");
        prompt.push_str(ctx);
    }
    prompt
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n…(truncated)");
    out
}

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
    )
}

fn is_text_like_ext(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "md"
            | "markdown"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "svg"
            | "html"
            | "css"
            | "csv"
            | "tsv"
            | "rs"
            | "py"
            | "js"
            | "ts"
            | "jsx"
            | "tsx"
            | "go"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "java"
            | "cs"
            | "sh"
            | "ps1"
            | "sql"
            | "log"
    )
}

fn resolve_file_attachment(path: &Path, text_blocks: &mut Vec<String>, images: &mut Vec<(Vec<u8>, String)>) {
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            text_blocks.push(format!("[File: {label} — unreadable: {err}]"));
            return;
        }
    };
    if !meta.is_file() {
        text_blocks.push(format!("[File: {label} — not a regular file]"));
        return;
    }
    if meta.len() > MAX_ATTACHMENT_BYTES {
        text_blocks.push(format!(
            "[File: {label} — skipped ({} bytes exceeds {} MB limit)]",
            meta.len(),
            MAX_ATTACHMENT_BYTES / (1024 * 1024)
        ));
        return;
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) => {
            text_blocks.push(format!("[File: {label} — read failed: {err}]"));
            return;
        }
    };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if is_image_ext(&ext) {
        let mime = detect_image_mime(&bytes).to_string();
        images.push((bytes, mime));
        text_blocks.push(format!("[Attached image file: {label}]"));
    } else if ext == "svg" {
        let xml = String::from_utf8_lossy(&bytes);
        text_blocks.push(format!(
            "[Attached SVG: {label}]\n{}",
            truncate_chars(&xml, MAX_ATTACHMENT_TEXT_CHARS)
        ));
    } else if is_text_like_ext(&ext) || std::str::from_utf8(&bytes).is_ok() {
        let content = String::from_utf8_lossy(&bytes);
        text_blocks.push(format!(
            "[Attached file: {label}]\n{}",
            truncate_chars(&content, MAX_ATTACHMENT_TEXT_CHARS)
        ));
    } else {
        text_blocks.push(format!(
            "[Attached binary file: {label} ({} bytes)]",
            bytes.len()
        ));
    }
}

/// Resolves attachments lazily (reading `AiAttachment::File` bytes on the calling thread)
/// into a combined prompt string plus owned image buffers.
pub fn resolve_attachments(
    user_prompt: &str,
    attachments: &[AiAttachment],
) -> (String, Vec<(Vec<u8>, String)>) {
    let mut text_blocks = Vec::new();
    let mut images = Vec::new();

    for att in attachments {
        match att {
            AiAttachment::Text { label, content } => {
                if !content.trim().is_empty() {
                    text_blocks.push(format!(
                        "[{label}]\n{}",
                        truncate_chars(content, MAX_ATTACHMENT_TEXT_CHARS)
                    ));
                }
            }
            AiAttachment::Image { label, bytes, mime } => {
                if !bytes.is_empty() {
                    images.push((bytes.clone(), mime.clone()));
                    text_blocks.push(format!("[Attached image: {label}]"));
                }
            }
            AiAttachment::Svg { label, xml } => {
                if !xml.trim().is_empty() {
                    text_blocks.push(format!(
                        "[Attached SVG: {label}]\n{}",
                        truncate_chars(xml, MAX_ATTACHMENT_TEXT_CHARS)
                    ));
                }
            }
            AiAttachment::File { path } => {
                resolve_file_attachment(path, &mut text_blocks, &mut images);
            }
        }
    }

    let trimmed = user_prompt.trim();
    let combined = if text_blocks.is_empty() {
        trimmed.to_string()
    } else if trimmed.is_empty() {
        text_blocks.join("\n\n")
    } else {
        format!("{}\n\n{}", text_blocks.join("\n\n"), trimmed)
    };
    (combined, images)
}

/// Executes a single `AI` node request off the UI thread.
pub fn run_ai_node_request(
    config: &AiConfig,
    model_override: Option<&str>,
    system_prompt: Option<&str>,
    user_prompt: &str,
    mode: AiNodeOutputMode,
    attachments: &[AiAttachment],
    cancel: Option<&AtomicBool>,
) -> Result<AiNodeRunResult, String> {
    let (combined_prompt, owned_images) = resolve_attachments(user_prompt, attachments);
    if combined_prompt.trim().is_empty() && owned_images.is_empty() {
        return Err("Prompt is empty and no inputs are attached".to_string());
    }
    let image_inputs: Vec<ImageInput<'_>> = owned_images
        .iter()
        .map(|(bytes, mime)| ImageInput {
            bytes: bytes.as_slice(),
            mime_type: mime.as_str(),
        })
        .collect();

    if mode == AiNodeOutputMode::Image {
        let effective_model = config.effective_image_model(model_override, &[]);
        let opts = CompleteOptions {
            model_override: (!effective_model.is_empty()).then_some(effective_model.as_str()),
            temperature: 0.3,
            think_override: None,
            response_modalities_image: true,
            cancel,
        };
        let reply = generate_image_with_inputs(config, &combined_prompt, &image_inputs, opts)?;
        let image_bytes = reply
            .files
            .iter()
            .find(|f| f.is_raster_image())
            .map(|f| f.bytes.clone());
        let svg_xml = reply
            .files
            .iter()
            .find(|f| f.is_svg())
            .map(|f| String::from_utf8_lossy(&f.bytes).into_owned());
        let text = if !reply.content.trim().is_empty() {
            Some(reply.content)
        } else {
            image_bytes
                .as_ref()
                .map(|b| format!("Generated image ({} bytes)", b.len()))
        };
        return Ok(AiNodeRunResult {
            text,
            image_bytes,
            svg_xml,
            files: reply.files,
            thinking: reply.thinking,
            usage: reply.usage,
            ..Default::default()
        });
    }

    let opts = CompleteOptions {
        model_override: model_override.map(str::trim).filter(|m| !m.is_empty()),
        temperature: 0.3,
        think_override: None,
        response_modalities_image: matches!(mode, AiNodeOutputMode::Auto | AiNodeOutputMode::Any),
        cancel,
    };

    let effective_system = match mode {
        AiNodeOutputMode::Svg => {
            let base = "Return ONLY a valid, self-contained <svg xmlns=\"http://www.w3.org/2000/svg\" ...>...</svg> document with no explanation or markdown prose. If an existing target SVG is attached, edit it according to the user's request while preserving its viewBox, geometry, and attributes that were not requested to change.";
            match system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
                Some(extra) => format!("{base}\n{extra}"),
                None => base.to_string(),
            }
        }
        AiNodeOutputMode::Any => {
            let base = build_canvas_agent_system_prompt(PromptAgentScope::Auto);
            match system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
                Some(extra) => format!("{base}\n\n{extra}"),
                None => base,
            }
        }
        _ => system_prompt.unwrap_or_default().trim().to_string(),
    };
    let sys_opt = (!effective_system.is_empty()).then_some(effective_system.as_str());

    let reply = if image_inputs.is_empty() {
        complete_with_options(config, sys_opt, &combined_prompt, opts)?
    } else {
        complete_vision_with_options(config, sys_opt, &combined_prompt, &image_inputs, opts)?
    };

    let image_bytes = reply
        .files
        .iter()
        .find(|f| f.is_raster_image())
        .map(|f| f.bytes.clone());

    let mut svg_xml = match mode {
        AiNodeOutputMode::Svg | AiNodeOutputMode::Auto | AiNodeOutputMode::Any => {
            extract_svg_block(&reply.content)
        }
        _ => None,
    };
    if svg_xml.is_none()
        && let Some(svg_file) = reply.files.iter().find(|f| f.is_svg())
    {
        svg_xml = Some(String::from_utf8_lossy(&svg_file.bytes).into_owned());
    }

    let any_json = match mode {
        AiNodeOutputMode::Any => Some(reply.content.clone()),
        AiNodeOutputMode::Auto => {
            matches!(
                parse_prompt_agent_response(&reply.content),
                PromptAgentOutput::Commands { .. }
            )
            .then(|| reply.content.clone())
        }
        _ => None,
    };

    Ok(AiNodeRunResult {
        text: Some(reply.content),
        image_bytes,
        svg_xml,
        any_json,
        files: reply.files,
        thinking: reply.thinking,
        usage: reply.usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::client::{decode_base64, encode_base64};

    #[test]
    fn decode_base64_roundtrips_encode_base64() {
        for sample in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"foobar",
            b"\x89PNG\r\n\x1a\nhello world",
        ] {
            let encoded = encode_base64(sample);
            let decoded = decode_base64(&encoded).unwrap();
            assert_eq!(decoded, sample);
        }
    }

    #[test]
    fn parse_prompt_agent_handles_commands_json_fenced_svg_code_and_text() {
        let raw_cmds = r#"<think>plan</think>{"mode":"commands","summary":"Add box","commands":[{"cmd":"add_rect","name":"Box","width":100,"height":60}]}"#;
        match parse_prompt_agent_response(raw_cmds) {
            PromptAgentOutput::Commands { summary, commands } => {
                assert_eq!(summary, "Add box");
                assert_eq!(commands.len(), 1);
            }
            other => panic!("expected Commands, got {other:?}"),
        }

        let fenced_json = "```json\n{\"mode\":\"commands\",\"summary\":\"Two\",\"commands\":[{\"cmd\":\"add_text\",\"name\":\"T\",\"text\":\"Hi\"}]}\n```";
        assert!(matches!(
            parse_prompt_agent_response(fenced_json),
            PromptAgentOutput::Commands { .. }
        ));

        let raw_svg = "Here is your icon:\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\"><circle cx=\"5\" cy=\"5\" r=\"4\"/></svg>";
        match parse_prompt_agent_response(raw_svg) {
            PromptAgentOutput::Svg { svg, .. } => {
                assert!(svg.starts_with("<svg"));
                assert!(svg.ends_with("</svg>"));
            }
            other => panic!("expected Svg, got {other:?}"),
        }

        let fenced_code = "```rust\nfn main() {}\n```";
        match parse_prompt_agent_response(fenced_code) {
            PromptAgentOutput::Code { language, code, .. } => {
                assert_eq!(language, "rust");
                assert_eq!(code, "fn main() {}");
            }
            other => panic!("expected Code, got {other:?}"),
        }

        match parse_prompt_agent_response("Plain single sentence reply.") {
            PromptAgentOutput::Text { text, .. } => {
                assert_eq!(text, "Plain single sentence reply.");
            }
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn resolve_attachments_reads_file_lazily() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_ai_att_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let txt_path = dir.join("note.txt");
        std::fs::write(&txt_path, "hello from file").unwrap();
        let svg_path = dir.join("icon.svg");
        std::fs::write(&svg_path, "<svg><rect width=\"1\" height=\"1\"/></svg>").unwrap();

        let (prompt, images) = resolve_attachments(
            "Summarize",
            &[
                AiAttachment::File { path: txt_path },
                AiAttachment::File { path: svg_path },
            ],
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert!(images.is_empty());
        assert!(prompt.contains("hello from file"), "{prompt}");
        assert!(prompt.contains("<svg>"), "{prompt}");
        assert!(prompt.contains("Summarize"), "{prompt}");
    }

    #[test]
    fn system_prompt_contains_valid_cmd_few_shot_example() {
        let prompt = build_canvas_agent_system_prompt(PromptAgentScope::Auto);
        assert!(prompt.contains(r#""cmd": "add_path""#), "{prompt}");
        let (_, example_json) = prompt
            .split_once("Example response (draw a pink heart path with white stroke):\n")
            .expect("few-shot example missing");
        match parse_prompt_agent_response(example_json) {
            PromptAgentOutput::Commands { summary, commands } => {
                assert_eq!(summary, "Draw pink heart");
                assert_eq!(commands.len(), 1);
                assert_eq!(commands[0].get("cmd").and_then(Value::as_str), Some("add_path"));
                assert_eq!(commands[0].get("name").and_then(Value::as_str), Some("Heart"));
            }
            other => panic!("expected Commands, got {other:?}"),
        }
    }

    #[test]
    fn normalize_ai_command_batch_handles_common_llm_mistakes() {
        let raw = vec![
            // Externally tagged + named/hex colors + missing name
            serde_json::json!({
                "add_path": {
                    "d": "M 0 0 L 10 0 L 10 10 Z",
                    "fill": "pink",
                    "stroke": "#fff",
                    "stroke_width": 4
                }
            }),
            // camelCase command + nested args + 0..255 RGB + missing name + radius alias
            serde_json::json!({
                "command": "addRect",
                "args": {
                    "width": 120,
                    "height": 60,
                    "radius": 8,
                    "fill": { "r": 255, "g": 128, "b": 0 }
                }
            }),
            // type discriminator + content alias + hex fill
            serde_json::json!({
                "type": "add_text",
                "content": "Hello",
                "color": "#112233"
            }),
            // add_node must preserve params object untouched
            serde_json::json!({
                "cmd": "add_node",
                "kind": "value",
                "params": { "value": 42.0 }
            }),
            // gradient fill must preserve kind
            serde_json::json!({
                "cmd": "add_rect",
                "name": "Grad",
                "width": 100,
                "height": 50,
                "fill": {
                    "kind": "linear",
                    "start": [0.0, 0.0],
                    "end": [1.0, 0.0],
                    "stops": [
                        { "offset": 0.0, "color": "#ff0000" },
                        { "offset": 1.0, "color": "blue" }
                    ]
                }
            }),
        ];

        let normalized = normalize_ai_command_batch(raw);
        let parsed: Vec<duckx_core::Command> =
            serde_json::from_value(Value::Array(normalized.clone()))
                .expect("normalized commands should deserialize cleanly");
        assert_eq!(parsed.len(), 5);

        // Verify add_node kept params intact
        assert_eq!(
            normalized[3].pointer("/params/value").and_then(Value::as_f64),
            Some(42.0)
        );
        // Verify gradient kept kind intact and normalized stop colors
        assert_eq!(
            normalized[4].pointer("/fill/kind").and_then(Value::as_str),
            Some("linear")
        );
        assert_eq!(
            normalized[4]
                .pointer("/fill/stops/0/color/r")
                .and_then(Value::as_f64),
            Some(1.0)
        );
    }

    #[test]
    fn build_command_repair_prompt_includes_error_and_previous_commands() {
        let bad = vec![serde_json::json!({ "name": "Heart", "d": "M 0 0" })];
        let prompt = build_command_repair_prompt("draw heart", &bad, "missing field `cmd`");
        assert!(prompt.contains("missing field `cmd`"), "{prompt}");
        assert!(prompt.contains("draw heart"), "{prompt}");
        assert!(prompt.contains(r#""name":"Heart""#), "{prompt}");
        assert!(prompt.contains(r#""mode":"commands""#), "{prompt}");
    }

    #[test]
    fn canvas_agent_tool_definitions_expose_all_tools() {
        let defs = canvas_agent_tool_definitions();
        let arr = defs.as_array().expect("tool definitions should be an array");
        assert_eq!(arr.len(), 8);
        let names: Vec<&str> = arr
            .iter()
            .filter_map(|t| t.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            names,
            vec![
                "inspect_canvas",
                "exec_commands",
                "lint_canvas",
                "undo",
                "lookup_schema",
                "rasterize_to_image",
                "generate_image",
                "return_file",
            ]
        );
        let sys = build_tool_agent_system_prompt(PromptAgentScope::Auto);
        assert!(sys.contains("exec_commands"));
        assert!(sys.contains("inspect_canvas"));
        assert!(sys.contains("lookup_schema"));
        assert!(sys.contains("rasterize_to_image"));
        assert!(sys.contains("generate_image"));
        assert!(sys.contains("return_file"));
    }

    #[test]
    fn normalize_ai_command_maps_clipboard_aliases_and_singular_key() {
        let raw = vec![
            serde_json::json!({ "cmd": "copy", "key": "obj_1" }),
            serde_json::json!({ "cmd": "cut_objects", "key": "obj_2" }),
            serde_json::json!({ "cmd": "paste_objects", "in_place": true }),
            serde_json::json!({ "cmd": "clone", "key": "obj_3" }),
            serde_json::json!({ "cmd": "remove", "key": "obj_4" }),
        ];
        let normalized = normalize_ai_command_batch(raw);
        let parsed: Vec<duckx_core::Command> =
            serde_json::from_value(Value::Array(normalized))
                .expect("normalized clipboard/edit commands should deserialize");
        assert_eq!(parsed.len(), 5);
    }

    #[test]
    fn try_parse_direct_agent_json_handles_all_supported_shapes() {
        // Envelope with mode + summary
        let env = r#"{"mode":"commands","summary":"Two rects","commands":[{"cmd":"add_rect","width":80,"height":40}]}"#;
        match try_parse_direct_agent_json(env) {
            Some(PromptAgentOutput::Commands { summary, commands }) => {
                assert_eq!(summary, "Two rects");
                assert_eq!(commands.len(), 1);
            }
            other => panic!("expected Commands envelope, got {other:?}"),
        }

        // Commands without explicit mode
        let no_mode = r#"{"commands":[{"cmd":"add_text","text":"Hello"}]}"#;
        assert!(matches!(
            try_parse_direct_agent_json(no_mode),
            Some(PromptAgentOutput::Commands { commands, .. }) if commands.len() == 1
        ));

        // Bare array
        let bare_arr = r#"[{"cmd":"add_rect","width":50,"height":50}]"#;
        assert!(matches!(
            try_parse_direct_agent_json(bare_arr),
            Some(PromptAgentOutput::Commands { commands, .. }) if commands.len() == 1
        ));

        // Single command object + externally-tagged
        let single = r#"{"cmd":"add_text","text":"Hi"}"#;
        assert!(matches!(
            try_parse_direct_agent_json(single),
            Some(PromptAgentOutput::Commands { summary, commands })
                if summary == "JSON (add_text)" && commands.len() == 1
        ));
        let tagged = r#"{"add_rect":{"width":100,"height":50}}"#;
        assert!(matches!(
            try_parse_direct_agent_json(tagged),
            Some(PromptAgentOutput::Commands { summary, commands })
                if summary == "JSON (add_rect)" && commands.len() == 1
        ));

        // Fenced json with leading think tag
        let fenced = "<think>drafting</think>\n```json\n{\"cmd\":\"add_ellipse\",\"width\":40,\"height\":40}\n```";
        assert!(matches!(
            try_parse_direct_agent_json(fenced),
            Some(PromptAgentOutput::Commands { commands, .. }) if commands.len() == 1
        ));

        // Card envelope
        let card = r#"{"mode":"svg","summary":"Icon","content":"<svg></svg>"}"#;
        assert!(matches!(
            try_parse_direct_agent_json(card),
            Some(PromptAgentOutput::Svg { summary, svg })
                if summary == "Icon" && svg == "<svg></svg>"
        ));

        // Rasterize alias + singular key
        let rast = r#"{"cmd":"rasterize","key":"obj_1"}"#;
        match try_parse_direct_agent_json(rast) {
            Some(PromptAgentOutput::Commands { commands, .. }) => {
                assert_eq!(
                    commands[0].get("cmd").and_then(Value::as_str),
                    Some("rasterize_to_image")
                );
                assert_eq!(
                    commands[0].get("keys"),
                    Some(&serde_json::json!(["obj_1"]))
                );
            }
            other => panic!("expected rasterize command, got {other:?}"),
        }

        // Plain natural-language prompt fast-rejects to None
        assert!(try_parse_direct_agent_json("Draw a pink heart in the center").is_none());
        assert!(try_parse_direct_agent_json("   ").is_none());

        // Prose-wrapped JSON extracts cleanly
        let prose = "Here is your vector path:\n{\"mode\":\"commands\",\"summary\":\"Icon\",\"commands\":[{\"cmd\":\"add_rect\",\"width\":40,\"height\":40}]}\nHope this helps!";
        assert!(matches!(
            try_parse_direct_agent_json(prose),
            Some(PromptAgentOutput::Commands { summary, commands })
                if summary == "Icon" && commands.len() == 1
        ));

        // UTF-8 BOM-prefixed JSON parses cleanly
        let bom = "\u{feff}{\"cmd\":\"add_rect\",\"width\":40,\"height\":40}";
        assert!(matches!(
            try_parse_direct_agent_json(bom),
            Some(PromptAgentOutput::Commands { commands, .. }) if commands.len() == 1
        ));

        // Arbitrary non-Duckx JSON is rejected so canvas Ctrl+V pastes as text
        assert!(try_parse_direct_agent_json(r#"{"type":"module","name":"pkg"}"#).is_none());
        assert!(try_parse_direct_agent_json(r#"{"user":{"name":"Alice"}}"#).is_none());
    }

    #[test]
    fn build_web_ai_system_prompt_embeds_snapshot() {
        assert_eq!(
            PromptAgentScope::parse("json"),
            Some(PromptAgentScope::DirectJson)
        );
        assert_eq!(
            PromptAgentScope::parse("image"),
            Some(PromptAgentScope::GenerateImage)
        );
        let tools = canvas_agent_tool_definitions();
        let tool_names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(tool_names.contains(&"generate_image"));
        assert!(tool_names.contains(&"return_file"));

        let file_json = r##"{"mode":"file","summary":"Report","filename":"report.md","content":"# Hi"}"##;
        match parse_direct_agent_json_detailed(file_json).unwrap() {
            PromptAgentOutput::Files { summary, files, .. } => {
                assert_eq!(summary, "Report");
                assert_eq!(files.len(), 1);
                assert_eq!(files[0].name.as_deref(), Some("report.md"));
                assert_eq!(files[0].bytes, b"# Hi");
            }
            other => panic!("expected Files, got {other:?}"),
        }

        let fake_png = b"\x89PNG\r\n\x1a\npng";
        let img_json = format!(
            r#"{{"mode":"image","summary":"Icon","filename":"icon.png","content_base64":"{}"}}"#,
            crate::ai::client::encode_base64(fake_png)
        );
        match parse_direct_agent_json_detailed(&img_json).unwrap() {
            PromptAgentOutput::Files { summary, files, .. } => {
                assert_eq!(summary, "Icon");
                assert_eq!(files[0].bytes, fake_png);
                assert!(files[0].is_raster_image());
            }
            other => panic!("expected Files, got {other:?}"),
        }
        let prompt = build_web_ai_system_prompt(
            PromptAgentScope::DirectJson,
            "Viewport center: (100, 50), zoom: 100%",
        );
        assert!(prompt.contains("Web AI Workflow:"));
        assert!(prompt.contains("```json"));
        assert!(prompt.contains("Prompt Palette (JSON mode)"));
        assert!(prompt.contains("Current Canvas Snapshot:"));
        assert!(prompt.contains("Viewport center: (100, 50), zoom: 100%"));
        assert!(prompt.contains("rasterize_to_image"));
        assert!(prompt.contains("add_image"));
    }

    #[test]
    fn parse_direct_agent_json_detailed_and_feedback() {
        let truncated = "{\n  \"mode\": \"commands\",\n  \"commands\": [\n    {\"cmd\": \"add_node\", \"";
        let err = parse_direct_agent_json_detailed(truncated).unwrap_err();
        assert!(err.contains("line"), "{err}");
        assert!(err.contains("truncated"), "{err}");

        let feedback = build_web_ai_error_feedback(&err, truncated);
        assert!(feedback.contains(&err), "{feedback}");
        assert!(feedback.contains("cut off mid-JSON"), "{feedback}");
        assert!(feedback.contains("Tail where it stopped:"), "{feedback}");
        assert!(feedback.contains("```json"), "{feedback}");

        let bad_cmd = r#"{"cmd":"add_rect","width":"not_a_number"}"#;
        let cmd_err = parse_direct_agent_json_detailed(bad_cmd).unwrap_err();
        assert!(cmd_err.contains("Invalid command"), "{cmd_err}");
    }

    #[test]
    fn normalize_ai_command_maps_patch_and_nudge_aliases() {
        let raw = vec![
            serde_json::json!({ "cmd": "update_object", "key": "k1", "patch": { "fill": "#ff0000" } }),
            serde_json::json!({ "cmd": "move_objects", "key": "k1", "dx": 10.0, "dy": 20.0 }),
        ];
        let normalized = normalize_ai_command_batch(raw);
        let parsed: Vec<duckx_core::Command> =
            serde_json::from_value(Value::Array(normalized))
                .expect("update_object and move_objects should normalize to valid commands");
        assert!(matches!(parsed[0], duckx_core::Command::PatchObject { .. }));
        assert!(matches!(parsed[1], duckx_core::Command::NudgeByKeys { .. }));
    }

    #[test]
    fn normalize_ai_command_maps_markdown_and_code_content_aliases() {
        let raw = vec![
            serde_json::json!({
                "cmd": "add_object",
                "name": "Note",
                "kind": "markdown",
                "data": { "content": "# Hello", "width": 380.0, "height": 260.0 }
            }),
            serde_json::json!({
                "cmd": "add_object",
                "name": "Snippet",
                "kind": "code_block",
                "content": "fn main() {}",
                "language": "rust"
            }),
            serde_json::json!({
                "cmd": "patch_object",
                "key": "md1",
                "patch": { "content": "# Updated" }
            }),
        ];
        let normalized = normalize_ai_command_batch(raw);
        assert_eq!(
            normalized[0]
                .pointer("/data/markdown")
                .and_then(Value::as_str),
            Some("# Hello")
        );
        assert!(normalized[0].pointer("/data/content").is_none());
        assert_eq!(
            normalized[1].pointer("/data/code").and_then(Value::as_str),
            Some("fn main() {}")
        );
        assert_eq!(
            normalized[1]
                .pointer("/data/language")
                .and_then(Value::as_str),
            Some("rust")
        );
        assert!(normalized[1].get("content").is_none());
        assert_eq!(
            normalized[2]
                .pointer("/patch/markdown")
                .and_then(Value::as_str),
            Some("# Updated")
        );
        assert!(normalized[2].pointer("/patch/content").is_none());

        let parsed: Vec<duckx_core::Command> =
            serde_json::from_value(Value::Array(normalized.clone()))
                .expect("normalized markdown/code commands should deserialize");
        assert_eq!(parsed.len(), 3);

        let doc = duckx_core::Document::new();
        let data = normalized[0]
            .get("data")
            .cloned()
            .expect("markdown add_object should keep data");
        duckx_core::payload_from_kind_and_json("markdown", data, &doc)
            .expect("normalized markdown payload should decode");
        let code_data = normalized[1]
            .get("data")
            .cloned()
            .expect("code add_object should keep data");
        duckx_core::payload_from_kind_and_json("code_block", code_data, &doc)
            .expect("normalized code payload should decode");
    }
}
