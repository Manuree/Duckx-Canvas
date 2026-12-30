//! Bottom-centered AI Prompt Palette (`Ctrl+Shift+P`) driven through the
//! in-process Live Bridge (`Editor::exec_live_commands`).
//!
//! Zero overhead when idle or on an empty board:
//! - The multiline [`TextSession`] entity is created lazily on first open.
//! - When closed and no request is running, [`Editor::prompt_palette_overlay`]
//!   returns `None` immediately (0 GPUI elements, 0 threads, 0 timers).
//! - Context JSON is built strictly on demand when the user submits.
//! - AI providers are never auto-probed on startup or open.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use duckx_core::{
    AppPaths, Command, InspectOptions, LintOptions, MapOptions, Payload, SpatialOptions,
    analyze_spatial, inspect_document_with_options, inspect_viewport_json, lint_document,
    render_ascii_map,
};
use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, CursorStyle, Entity, ExternalPaths,
    FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Size,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_duckx::{
    Button, ButtonVariant, Density, Dropdown, DropdownItem, DropdownOption, Elevation, Frame,
    FrameTier, Icon, Popover, PopoverPlacement, ProgressBar, SnackbarKind, SurfaceKind,
    Text as UiText, Theme, chrome_layout, to_hsla,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Editor;
use super::prompt_palette_files::PromptReturnedFile;
use crate::ai::{
    AiAttachment, AiProviderKind, AiReply, AiReturnedFile, AiToolCall, AiToolChatReply,
    CompleteOptions, PromptAgentOutput, PromptAgentScope, build_canvas_agent_system_prompt,
    build_command_repair_prompt, build_multimodal_fallback_system_prompt,
    build_tool_agent_system_prompt, build_web_ai_error_feedback, build_web_ai_system_prompt,
    canvas_agent_tool_definitions, complete_chat_with_tools, complete_vision_with_options,
    complete_with_options, decode_base64, detect_image_mime, encode_base64,
    generate_image_with_inputs, is_image_capable_model, is_imagen_predict_model,
    normalize_ai_command_batch, parse_direct_agent_json_detailed, parse_prompt_agent_response,
    resolve_attachments, try_parse_direct_agent_json,
};
use crate::project::TextPaint;
use crate::tasks::{TaskId, TaskKind};
use crate::text_edit::{InlinePill, TextSession};

const PALETTE_MAX_W: f32 = 580.0;
const PALETTE_MIN_W: f32 = 280.0;
const INPUT_MIN_H: f32 = 64.0;
const INPUT_MAX_H: f32 = 148.0;
const MAX_HISTORY: usize = 30;
const MAX_RECENT_VISIBLE: usize = 12;
const MAX_SELECTED_IMAGES: usize = 2;
const MAX_AGENT_TURNS: u8 = 6;
const MAX_DROP_JSON_BYTES: u64 = 4 * 1024 * 1024;
const MODEL_REFRESH_ID: &str = "__refresh_models__";
const MODEL_SETTINGS_ID: &str = "__ai_settings__";
const MODEL_DEFAULT_ID: &str = "__default_model__";

const BUILTIN_PROMPT_PRESETS: &[(&str, &str)] = &[
    (
        "Draw in viewport center",
        "Draw a clean rounded card centered in the current viewport with a title and subtitle",
    ),
    (
        "Count objects in viewport",
        "Count all objects currently visible in the viewport and list their names and kinds",
    ),
    (
        "Tidy & align selection",
        "Arrange the selected objects cleanly in a balanced layout with consistent spacing and no overlaps",
    ),
    (
        "Flowchart from selection",
        "Connect the selected objects into a clean left-to-right flowchart with labeled arrows",
    ),
    (
        "Summarize selection",
        "Summarize the selected objects into a concise Markdown note placed next to them",
    ),
    (
        "Generate SVG icon",
        "Generate a crisp minimal SVG icon placed in the center of the current viewport",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PromptPreset {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) prompt: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PromptPaletteStore {
    #[serde(default)]
    recent: Vec<String>,
    #[serde(default)]
    presets: Vec<PromptPreset>,
}

enum PromptWorkerMsg {
    ToolChat(AiToolChatReply),
    Legacy {
        output: PromptAgentOutput,
        files: Vec<AiReturnedFile>,
    },
    ImageGen {
        call_id: Option<String>,
        name: Option<String>,
        placement: Option<(f32, f32, Option<f32>, Option<f32>)>,
        reply: AiReply,
    },
}

struct PromptPaletteJob {
    task_id: TaskId,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<PromptWorkerMsg, String>>,
    status: String,
    model_label: String,
    attempt: u8,
    turn: u8,
    tools_enabled: bool,
    executed_any_tool: bool,
    returned_file_count: usize,
    last_summary: Option<String>,
    pending_tool_calls: VecDeque<AiToolCall>,
    original_prompt: String,
    context_text: String,
    system_prompt: String,
    model_override: Option<String>,
    messages: Vec<serde_json::Value>,
    attachments: Vec<AiAttachment>,
    image_attachments: Vec<AiAttachment>,
}

#[derive(Default)]
pub(crate) struct PromptPaletteState {
    open: bool,
    input: Option<Entity<TextSession>>,
    draft: String,
    scope: PromptAgentScope,
    model_override: Option<String>,
    history: VecDeque<String>,
    history_index: Option<usize>,
    loaded_store: bool,
    presets: Vec<PromptPreset>,
    recent_open: bool,
    presets_open: bool,
    picking_object: bool,
    pick_hover_id: Option<duckx_core::ObjectId>,
    pill_rng_state: u64,
    last_pill_rgb: Option<[u8; 3]>,
    active_job: Option<PromptPaletteJob>,
    error: Option<String>,
    returned_files: Vec<PromptReturnedFile>,
    returned_caption: Option<String>,
    next_returned_file_id: u64,
    pump: bool,
}

impl PromptPaletteState {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn returned_files(&self) -> &[PromptReturnedFile] {
        &self.returned_files
    }

    pub(super) fn returned_caption(&self) -> Option<&str> {
        self.returned_caption.as_deref()
    }

    pub(super) fn alloc_returned_file_id(&mut self) -> u64 {
        self.next_returned_file_id = self.next_returned_file_id.wrapping_add(1);
        self.next_returned_file_id
    }

    pub(super) fn push_returned_file(&mut self, file: PromptReturnedFile) {
        self.returned_files.push(file);
    }

    pub(super) fn clear_returned_files(&mut self) {
        self.returned_files.clear();
        self.returned_caption = None;
    }

    pub(crate) fn focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        self.input
            .as_ref()
            .map(|entity| entity.read(cx).focus_handle.clone())
    }

    pub(crate) fn is_running(&self) -> bool {
        self.active_job.is_some()
    }

    pub(crate) fn is_picking(&self) -> bool {
        self.open && self.picking_object
    }

    pub(crate) fn close(&mut self) -> bool {
        let was_open = self.open;
        self.open = false;
        self.recent_open = false;
        self.presets_open = false;
        self.picking_object = false;
        self.pick_hover_id = None;
        self.history_index = None;
        was_open
    }

    pub(crate) fn reset(&mut self) {
        self.open = false;
        self.draft.clear();
        self.recent_open = false;
        self.presets_open = false;
        self.picking_object = false;
        self.pick_hover_id = None;
        self.history_index = None;
        self.error = None;
        self.returned_files.clear();
        self.returned_caption = None;
        if let Some(job) = self.active_job.take() {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
    }

    fn ensure_store_loaded(&mut self) {
        if self.loaded_store {
            return;
        }
        self.loaded_store = true;
        let path = AppPaths::resolve().prompt_palette_path();
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let Ok(store) = serde_json::from_slice::<PromptPaletteStore>(&bytes) else {
            return;
        };
        for item in store.recent {
            let trimmed = item.trim();
            if !trimmed.is_empty() && !self.history.iter().any(|h| h == trimmed) {
                self.history.push_back(trimmed.to_string());
            }
        }
        while self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
        self.presets = store.presets;
    }

    fn save_store(&self) {
        let path = AppPaths::resolve().prompt_palette_path();
        let Some(parent) = path.parent() else {
            return;
        };
        let store = PromptPaletteStore {
            recent: self.history.iter().cloned().collect(),
            presets: self.presets.clone(),
        };
        let Ok(json_bytes) = serde_json::to_vec_pretty(&store) else {
            return;
        };
        let _ = std::fs::create_dir_all(parent);
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json_bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn short_preset_title(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or(prompt).trim();
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() <= 28 {
        first_line.to_string()
    } else {
        let mut s: String = chars.into_iter().take(27).collect();
        s.push('…');
        s
    }
}

fn lookup_prompt_schema_json(
    cmd_filter: Option<&str>,
    kind_filter: Option<&str>,
    query: Option<&str>,
) -> serde_json::Value {
    if let Some(kind) = kind_filter.map(str::trim).filter(|s| !s.is_empty()) {
        return match duckx_core::default_payload_for_kind(kind) {
            Ok(payload) => json!({
                "ok": true,
                "kind": kind,
                "default_payload": duckx_core::payload_to_json(&payload),
            }),
            Err(err) => json!({ "ok": false, "error": err }),
        };
    }

    const CATALOG: &[(&str, &str, &str)] = &[
        ("rasterize_to_image", "Rasterize objects (paths, shapes, text, SVGs, groups, containers) to PNG/JPEG/WebP on canvas.", "keys (required), format?, scale?, padding?, replace?, name?"),
        ("add_path", "Create a vector path from SVG path data `d`.", "name, d, x?, y?, fill?, stroke?, stroke_width?, parent_key?, as?"),
        ("add_rect", "Create a rectangle shape.", "name, x?, y?, width, height, corner_radius?, fill?, stroke?, stroke_width?, parent_key?, as?"),
        ("add_ellipse", "Create an ellipse/circle shape.", "name, x?, y?, width, height, fill?, stroke?, stroke_width?, parent_key?, as?"),
        ("add_polygon", "Create a regular polygon.", "name, sides, x?, y?, width, height, fill?, stroke?, stroke_width?, parent_key?, as?"),
        ("add_text", "Create a text object.", "name, text, x?, y?, width?, font_size?, color?, parent_key?, as?"),
        ("add_line", "Create a line or arrow.", "name, from, to, stroke?, stroke_width?, arrow_end?, parent_key?, as?"),
        ("add_flow", "Connect two objects with a flow arrow.", "from: {key}, to: {key}, label?, direction?"),
        ("add_container", "Create a Container (alias add_frame).", "name, x?, y?, width, height, corner_radius?, fill?, as?"),
        ("add_image", "Place a bitmap image from file_path or bytes_base64.", "name, file_path|bytes_base64, x?, y?, width?, height?, parent_key?, as?"),
        ("add_svg", "Place an SVG from file_path or bytes_base64.", "name, file_path|bytes_base64, x?, y?, width?, height?, parent_key?, as?"),
        ("replace_image", "Replace an image object's bytes.", "key, file_path|bytes_base64, width?, height?"),
        ("add_node", "Create a processing/AI/prompt node.", "name, kind, x?, y?, params?, as?"),
        ("connect_by_keys", "Wire two node sockets together.", "from_key, from_socket, to_key, to_socket"),
        ("group_by_keys", "Group objects into a persistent Group.", "keys, name?, as?"),
        ("ungroup_by_key", "Ungroup a Group into its members.", "key, as?"),
        ("make_clipping_mask", "Create a Clip Group using front-most path as mask.", "keys, name?, as?"),
        ("release_clipping_mask", "Convert a Clip Group back into a plain Group.", "key"),
        ("reorder_by_keys", "Reorder z-stack (front, forward, backward, back).", "keys, movement"),
        ("pathfinder", "Boolean combine selected paths (unite, subtract, intersect, exclude, divide).", "keys, op, as?"),
        ("make_compound_path", "Combine paths into one compound path.", "keys, as?"),
        ("release_compound_path", "Split a compound path into separate paths.", "key, as?"),
        ("outline_stroke", "Convert a path's stroke into a filled outline.", "key, as?"),
        ("set_path_fill_rule", "Set path fill rule (nonzero or evenodd).", "key, fill_rule"),
        ("set_transform", "Set exact position/rotation/scale on an object.", "key, x?, y?, rotation?, scale_x?, scale_y?"),
        ("set_size", "Resize an object's frame size.", "key, width, height"),
        ("set_parents", "Reparent objects into a Container/Group or root (null).", "keys, parent_key"),
        ("rename_by_key", "Rename an object.", "key, name"),
        ("copy_by_keys", "Copy objects to clipboard (optional out_path .duckxclip).", "keys, out_path?"),
        ("cut_by_keys", "Cut objects to clipboard and remove them.", "keys, out_path?"),
        ("paste", "Paste objects from clipboard, from_path, or bundle_base64.", "x?, y?, offset_x?, offset_y?, in_place?, from_path?, bundle_base64?, as?"),
        ("duplicate_by_keys", "Clone objects with optional offset.", "keys, offset_x?, offset_y?, as?"),
        ("duplicate_nodes_with_wires", "Clone nodes preserving internal & incoming wires.", "keys, offset_x?, offset_y?, as?"),
        ("delete_by_keys", "Delete objects by key.", "keys"),
        ("stack_layout", "Arrange objects in a row/column inside optional container.", "keys, direction, gap?, padding?, container_key?, fit_container?"),
        ("place_relative", "Place object relative to an anchor object.", "key, anchor_key, relation, gap?, align?"),
        ("patch_object", "Patch properties on an existing object.", "key, patch"),
        ("nudge_by_keys", "Offset objects by (dx, dy).", "keys, dx, dy"),
        ("move_by_key", "Move one object to exact (x, y).", "key, x, y"),
        ("align_by_keys", "Align objects (left, center_h, right, top, center_v, bottom).", "keys, align"),
        ("distribute_by_keys", "Distribute objects evenly (horizontal, vertical).", "keys, distribute"),
    ];

    if let Some(exact) = cmd_filter.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = exact.to_ascii_lowercase();
        if let Some((name, summary, fields)) = CATALOG.iter().find(|(n, _, _)| *n == lower) {
            return json!({
                "ok": true,
                "cmd": name,
                "summary": summary,
                "fields": fields,
            });
        }
        return json!({ "ok": false, "error": format!("Unknown command `{exact}`") });
    }

    let q = query.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let commands: Vec<serde_json::Value> = CATALOG
        .iter()
        .filter(|(n, s, _)| {
            q.is_empty() || n.contains(&q) || s.to_ascii_lowercase().contains(&q)
        })
        .map(|(n, s, f)| json!({ "cmd": n, "summary": s, "fields": f }))
        .collect();
    json!({ "ok": true, "commands": commands })
}

fn expand_prompt_with_pills(draft: &str, pills: &[InlinePill]) -> (String, Vec<String>) {
    if pills.is_empty() {
        return (draft.replace('\u{00A0}', " "), Vec::new());
    }
    let mut sorted = pills.to_vec();
    sorted.sort_by_key(|p| p.range.start);
    let mut expanded = String::with_capacity(draft.len() + sorted.len() * 24);
    let mut keys = Vec::new();
    let mut cursor = 0usize;
    for pill in sorted {
        let start = pill.range.start.min(draft.len()).max(cursor);
        let end = pill.range.end.min(draft.len()).max(start);
        expanded.push_str(&draft[cursor..start]);
        let label = draft[start..end].replace('\u{00A0}', " ");
        let clean = label.trim();
        expanded.push_str(&format!("@{clean}[key={}]", pill.id));
        if !keys.contains(&pill.id) {
            keys.push(pill.id);
        }
        cursor = end;
    }
    expanded.push_str(&draft[cursor..]);
    (expanded.replace('\u{00A0}', " "), keys)
}

fn theme_attachment_palette(theme: &Theme) -> Vec<gpui_duckx::Color> {
    let raw = [
        theme.node.socket.image,
        theme.node.socket.number,
        theme.node.socket.color,
        theme.node.socket.vec2,
        theme.node.socket.path,
        theme.node.socket.style,
        theme.node.socket.text,
        theme.node.socket.bool,
        theme.vector.z,
        theme.vector.x,
    ];
    let mut palette = Vec::with_capacity(raw.len());
    for color in raw {
        let rgb = color.to_rgb8();
        if !palette
            .iter()
            .any(|existing: &gpui_duckx::Color| existing.to_rgb8() == rgb)
        {
            palette.push(color);
        }
    }
    palette
}

fn pill_fg_for_bg(bg: gpui_duckx::Color) -> gpui::Hsla {
    let dark_ink = gpui_duckx::Color::rgb8(24, 26, 36);
    if gpui_duckx::Color::contrast_ratio(gpui_duckx::Color::WHITE, bg)
        >= gpui_duckx::Color::contrast_ratio(dark_ink, bg)
    {
        to_hsla(gpui_duckx::Color::WHITE)
    } else {
        to_hsla(dark_ink)
    }
}

fn next_pill_rand(state: &mut u64) -> u64 {
    if *state == 0 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        *state = nanos ^ 0xA5A5_5A5A_1234_5678;
        if *state == 0 {
            *state = 1;
        }
    }
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hsla_matches(a: gpui::Hsla, b: gpui::Hsla) -> bool {
    let dh = (a.h - b.h).abs();
    let hue_diff = dh.min(1.0 - dh);
    hue_diff < 0.02 && (a.s - b.s).abs() < 0.02 && (a.l - b.l).abs() < 0.02
}

fn pick_random_attachment_colors(
    theme: &Theme,
    used_bgs: &[gpui::Hsla],
    last_rgb: &mut Option<[u8; 3]>,
    rng_state: &mut u64,
) -> (gpui::Hsla, gpui::Hsla) {
    let palette = theme_attachment_palette(theme);
    let fresh_unused: Vec<_> = palette
        .iter()
        .copied()
        .filter(|c| {
            let hsla = to_hsla(*c);
            *last_rgb != Some(c.to_rgb8()) && !used_bgs.iter().any(|u| hsla_matches(*u, hsla))
        })
        .collect();
    let candidates: &[gpui_duckx::Color] = if !fresh_unused.is_empty() {
        &fresh_unused
    } else {
        let non_repeat: Vec<_> = palette
            .iter()
            .copied()
            .filter(|c| *last_rgb != Some(c.to_rgb8()))
            .collect();
        if !non_repeat.is_empty() {
            let idx = (next_pill_rand(rng_state) as usize) % non_repeat.len();
            let chosen = non_repeat[idx];
            *last_rgb = Some(chosen.to_rgb8());
            return (to_hsla(chosen), pill_fg_for_bg(chosen));
        }
        &palette
    };
    let idx = (next_pill_rand(rng_state) as usize) % candidates.len();
    let chosen = candidates[idx];
    *last_rgb = Some(chosen.to_rgb8());
    (to_hsla(chosen), pill_fg_for_bg(chosen))
}

fn short_model_label(model: &str) -> String {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return "Model".to_string();
    }
    let tail = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let chars: Vec<char> = tail.chars().collect();
    if chars.len() <= 20 {
        tail.to_string()
    } else {
        let mut s: String = chars.into_iter().take(19).collect();
        s.push('…');
        s
    }
}

impl Editor {
    fn ensure_prompt_palette_input(&mut self, cx: &mut Context<Self>) -> Entity<TextSession> {
        if let Some(entity) = &self.prompt_palette.input {
            return entity.clone();
        }
        let view = cx.entity();
        let view_finish = view.clone();
        let view_cancel = view.clone();
        let initial = self.prompt_palette.draft.clone();
        let entity = cx.new(|cx| {
            let mut session = TextSession::new(
                cx,
                initial,
                false,
                move |range, replacement, _window, cx| {
                    let rep = replacement.to_string();
                    view.update(cx, |this, cx| {
                        let draft = &mut this.prompt_palette.draft;
                        let mut start = range.start.min(draft.len());
                        while start > 0 && !draft.is_char_boundary(start) {
                            start -= 1;
                        }
                        let mut end = range.end.min(draft.len()).max(start);
                        while end < draft.len() && !draft.is_char_boundary(end) {
                            end += 1;
                        }
                        draft.replace_range(start..end, &rep);
                        this.prompt_palette.error = None;
                        this.prompt_palette.history_index = None;
                        cx.notify();
                    });
                },
                move |window, cx| {
                    view_finish.update(cx, |this, cx| {
                        this.submit_prompt_palette(window, cx);
                    });
                },
            );
            session.fill_parent = true;
            session.element_id = "prompt-palette-text-editor".into();
            session.submit_on_enter = true;
            session.set_on_cancel(move |window, cx| {
                view_cancel.update(cx, |this, cx| {
                    this.escape_prompt_palette(window, cx);
                });
            });
            session
        });
        self.prompt_palette.input = Some(entity.clone());
        entity
    }

    pub(crate) fn toggle_prompt_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_palette.is_open() {
            self.close_prompt_palette(window, cx);
        } else {
            self.open_prompt_palette(window, cx);
        }
    }

    pub(crate) fn open_prompt_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_transient_popovers();
        self.prompt_palette.ensure_store_loaded();
        self.prompt_palette.open = true;
        self.prompt_palette.error = None;
        let entity = self.ensure_prompt_palette_input(cx);
        let focus = entity.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close_prompt_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_palette.close() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn escape_prompt_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_palette.is_picking() {
            self.cancel_prompt_palette_pick(window, cx);
        } else if self.prompt_palette.is_running() {
            self.cancel_prompt_palette(cx);
        } else {
            self.close_prompt_palette(window, cx);
        }
    }

    pub(crate) fn toggle_prompt_palette_pick(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_palette.recent_open = false;
        self.prompt_palette.presets_open = false;
        self.prompt_palette.picking_object = !self.prompt_palette.picking_object;
        self.prompt_palette.pick_hover_id = None;
        if self.prompt_palette.picking_object {
            window.focus(&self.focus, cx);
        } else if let Some(entity) = &self.prompt_palette.input {
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn cancel_prompt_palette_pick(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prompt_palette.picking_object && self.prompt_palette.pick_hover_id.is_none() {
            return;
        }
        self.prompt_palette.picking_object = false;
        self.prompt_palette.pick_hover_id = None;
        if let Some(entity) = &self.prompt_palette.input {
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn resolve_pick_object(
        &self,
        hit_key: Option<&str>,
        world: duckx_core::Vec2,
    ) -> Option<duckx_core::ObjectId> {
        let doc = self.session.document();
        if let Some(id) = hit_key.and_then(|k| doc.object_by_key(k)) {
            return Some(id);
        }
        doc.hit_test_in_scope(world, self.session.isolated_group())
    }

    pub(crate) fn update_prompt_palette_pick_hover(
        &mut self,
        hit_key: Option<&str>,
        world: duckx_core::Vec2,
        cx: &mut Context<Self>,
    ) {
        let next = self.resolve_pick_object(hit_key, world);
        if self.prompt_palette.pick_hover_id != next {
            self.prompt_palette.pick_hover_id = next;
            cx.notify();
        }
    }

    pub(crate) fn complete_prompt_palette_pick(
        &mut self,
        hit_key: Option<&str>,
        screen: duckx_core::Vec2,
        keep_picking: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let world = self.session.context().viewport().screen_to_world(screen);
        let Some(id) = self.resolve_pick_object(hit_key, world) else {
            if !keep_picking {
                self.cancel_prompt_palette_pick(window, cx);
            }
            return;
        };
        let (key, label) = {
            let doc = self.session.document();
            let Some(obj) = doc.object(id) else {
                return;
            };
            let name = obj.name().trim();
            let fallback = doc
                .object_payload_ref(id)
                .map(duckx_core::payload_kind)
                .unwrap_or("object");
            let label = if name.is_empty() {
                fallback.to_string()
            } else {
                name.to_string()
            };
            (obj.key().to_string(), label)
        };
        let used_bgs: Vec<gpui::Hsla> = self
            .prompt_palette
            .input
            .as_ref()
            .map(|e| e.read(cx).inline_pills().iter().map(|p| p.bg).collect())
            .unwrap_or_default();
        let (pill_bg, pill_fg) = pick_random_attachment_colors(
            &self.themes.theme,
            &used_bgs,
            &mut self.prompt_palette.last_pill_rgb,
            &mut self.prompt_palette.pill_rng_state,
        );
        let entity = self.ensure_prompt_palette_input(cx);
        let focus_after = !keep_picking;
        if focus_after {
            self.prompt_palette.picking_object = false;
            self.prompt_palette.pick_hover_id = None;
        }
        window.defer(cx, move |window, cx| {
            entity.update(cx, |s, cx| {
                s.insert_inline_pill(key, &label, pill_bg, pill_fg, window, cx);
                if focus_after {
                    s.focus_handle.focus(window, cx);
                }
            });
        });
        cx.notify();
    }

    pub(super) fn prompt_palette_pick_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        if !self.prompt_palette.is_picking() {
            return None;
        }
        let id = self.prompt_palette.pick_hover_id?;
        let doc = self.session.document();
        let aabb = doc.world_aabb(id)?;
        let vp = self.session.context().viewport();
        let min_s = vp.world_to_screen(aabb.min);
        let max_s = vp.world_to_screen(aabb.max);
        let left = min_s.x.min(max_s.x);
        let top = min_s.y.min(max_s.y);
        let width = (max_s.x - min_s.x).abs().max(2.0);
        let height = (max_s.y - min_s.y).abs().max(2.0);
        let label = doc
            .object(id)
            .map(|o| o.name().to_string())
            .unwrap_or_default();
        let stroke = to_hsla(theme.accent);
        let fill_tint = stroke.opacity(0.14);
        let text_fg = pill_fg_for_bg(theme.accent);
        let mut el = div()
            .absolute()
            .left(px(left - 2.0))
            .top(px(top - 2.0))
            .w(px(width + 4.0))
            .h(px(height + 4.0))
            .rounded(px(theme.frame.small.radius))
            .border_2()
            .border_color(stroke)
            .bg(fill_tint);
        if !label.trim().is_empty() {
            el = el.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(-22.0))
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(stroke)
                    .text_xs()
                    .text_color(text_fg)
                    .whitespace_nowrap()
                    .child(label),
            );
        }
        Some(el.into_any_element())
    }

    pub(crate) fn cancel_prompt_palette(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.prompt_palette.active_job.take() {
            job.cancel_flag.store(true, Ordering::Relaxed);
            self.tasks.mark_cancelled(job.task_id, None);
        }
        self.prompt_palette.pump = false;
        cx.notify();
    }

    fn set_prompt_palette_draft(
        &mut self,
        next: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let len = next.len();
        self.prompt_palette.draft = next.clone();
        if let Some(entity) = self.prompt_palette.input.clone() {
            entity.update(cx, |s, cx| {
                s.set_content(next, len..len, cx);
            });
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn build_prompt_palette_context(&self, referenced_keys: &[String]) -> (String, Vec<AiAttachment>) {
        let doc = self.session.document();
        let vp = self.session.context().viewport();
        let world_bounds = vp.world_bounds();
        let center = vp.pan();
        let zoom = vp.zoom();
        let selected: Vec<_> = self.session.selection().iter().collect();
        let total_objects = doc.iter_objects().count();
        let visible_ids: Vec<_> = doc
            .stack_order()
            .into_iter()
            .filter(|&id| doc.world_aabb(id).is_some_and(|b| b.intersects(world_bounds)))
            .collect();
        let vis_count = visible_ids.len();

        let mut lines = Vec::new();
        let mut attachments = Vec::new();
        let mut image_count = 0usize;

        if !referenced_keys.is_empty() {
            lines.push(format!(
                "Referenced objects (explicitly picked by user, {}):",
                referenced_keys.len()
            ));
            for ref_key in referenced_keys {
                let Some(id) = doc.object_by_key(ref_key) else {
                    lines.push(format!("- key={ref_key} (not found)"));
                    continue;
                };
                let Some(obj) = doc.object(id) else {
                    continue;
                };
                let key = obj.key().to_string();
                let name = obj.name();
                let bounds_str = doc
                    .world_aabb(id)
                    .map(|b| {
                        format!(
                            "x={:.0},y={:.0},w={:.0},h={:.0}",
                            b.min.x,
                            b.min.y,
                            b.width(),
                            b.height()
                        )
                    })
                    .unwrap_or_default();
                let Some(payload) = doc.object_payload(id) else {
                    continue;
                };
                let kind = duckx_core::payload_kind(&payload);
                lines.push(format!("- key={key} kind={kind} name=\"{name}\" {bounds_str}"));
                let children: Vec<_> = doc
                    .iter_objects()
                    .filter_map(|(cid, cobj)| (cobj.parent() == Some(id)).then_some(cid))
                    .collect();
                if !children.is_empty() {
                    let names: Vec<String> = children
                        .iter()
                        .take(20)
                        .filter_map(|&cid| {
                            let cobj = doc.object(cid)?;
                            let ckind = doc
                                .object_payload_ref(cid)
                                .map(duckx_core::payload_kind)
                                .unwrap_or("unknown");
                            Some(format!("{}({ckind}:{}:)", cobj.name(), cobj.key()))
                        })
                        .collect();
                    lines.push(format!("  children({}): {}", children.len(), names.join(", ")));
                }
                match payload {
                    Payload::Text(t) if !t.content.trim().is_empty() => {
                        attachments.push(AiAttachment::Text {
                            label: format!("Referenced Text \"{name}\" ({key})"),
                            content: t.content.to_string(),
                        });
                    }
                    Payload::Markdown(md) if !md.markdown.trim().is_empty() => {
                        attachments.push(AiAttachment::Text {
                            label: format!("Referenced Markdown \"{name}\" ({key})"),
                            content: md.markdown.to_string(),
                        });
                    }
                    Payload::CodeBlock(code) if !code.code.trim().is_empty() => {
                        attachments.push(AiAttachment::Text {
                            label: format!("Referenced Code ({}) \"{name}\" ({key})", code.language),
                            content: code.code.to_string(),
                        });
                    }
                    Payload::Svg(svg) => {
                        if let Some(bytes) = doc.asset_bytes(svg.asset) {
                            attachments.push(AiAttachment::Svg {
                                label: format!("Referenced SVG \"{name}\" ({key})"),
                                xml: String::from_utf8_lossy(&bytes).into_owned(),
                            });
                        }
                    }
                    Payload::Image(img) if image_count < MAX_SELECTED_IMAGES => {
                        if let Some(bytes) = doc.asset_bytes(img.asset) {
                            let mime = detect_image_mime(&bytes).to_string();
                            attachments.push(AiAttachment::Image {
                                label: format!("Referenced Image \"{name}\" ({key})"),
                                bytes: bytes.to_vec(),
                                mime,
                            });
                            image_count += 1;
                        }
                    }
                    Payload::CopyFiles(cf) if !cf.from_path.trim().is_empty() => {
                        attachments.push(AiAttachment::Text {
                            label: format!("Referenced CopyFiles \"{name}\" ({key})"),
                            content: format!("from_path={}", cf.from_path),
                        });
                    }
                    _ => {}
                }
            }
        }
        lines.push(format!(
            "Viewport center: ({:.0}, {:.0}), bounds: [{:.0}, {:.0}]..[{:.0}, {:.0}], size: {:.0}×{:.0}, zoom: {:.0}%, objects in viewport: {vis_count} (total: {total_objects})",
            center.x,
            center.y,
            world_bounds.min.x,
            world_bounds.min.y,
            world_bounds.max.x,
            world_bounds.max.y,
            world_bounds.width(),
            world_bounds.height(),
            zoom * 100.0,
        ));
        if vis_count > 0 && vis_count <= 30 {
            lines.push(format!("Visible in viewport ({vis_count}):"));
            for id in &visible_ids {
                let Some(obj) = doc.object(*id) else {
                    continue;
                };
                let kind = doc
                    .object_payload_ref(*id)
                    .map(duckx_core::payload_kind)
                    .unwrap_or("unknown");
                let bounds_str = doc
                    .world_aabb(*id)
                    .map(|b| {
                        format!(
                            "x={:.0},y={:.0},w={:.0},h={:.0}",
                            b.min.x,
                            b.min.y,
                            b.width(),
                            b.height()
                        )
                    })
                    .unwrap_or_default();
                lines.push(format!(
                    "- key={} kind={kind} name=\"{}\" {bounds_str}",
                    obj.key(),
                    obj.name()
                ));
            }
        }

        if !selected.is_empty() && self.prompt_palette.scope != PromptAgentScope::GenerateCard {
            lines.push(format!("Selected objects ({}):", selected.len()));
            let mut image_count = 0usize;
            for id in selected.iter().copied().take(16) {
                let Some(obj) = doc.object(id) else {
                    continue;
                };
                let key = obj.key().to_string();
                let name = obj.name();
                let aabb = doc.world_aabb(id);
                let bounds_str = aabb
                    .map(|b| {
                        format!(
                            "x={:.0},y={:.0},w={:.0},h={:.0}",
                            b.min.x,
                            b.min.y,
                            b.width(),
                            b.height()
                        )
                    })
                    .unwrap_or_default();
                let Some(payload) = doc.object_payload(id) else {
                    continue;
                };
                let kind = duckx_core::payload_kind(&payload);
                lines.push(format!("- key={key} kind={kind} name=\"{name}\" {bounds_str}"));
                match payload {
                    Payload::Text(t) => {
                        if !t.content.trim().is_empty() {
                            attachments.push(AiAttachment::Text {
                                label: format!("Text \"{name}\" ({key})"),
                                content: t.content.to_string(),
                            });
                        }
                    }
                    Payload::Markdown(md) => {
                        if !md.markdown.trim().is_empty() {
                            attachments.push(AiAttachment::Text {
                                label: format!("Markdown \"{name}\" ({key})"),
                                content: md.markdown.to_string(),
                            });
                        }
                    }
                    Payload::CodeBlock(code) => {
                        if !code.code.trim().is_empty() {
                            attachments.push(AiAttachment::Text {
                                label: format!("Code ({}) \"{name}\" ({key})", code.language),
                                content: code.code.to_string(),
                            });
                        }
                    }
                    Payload::Svg(svg) => {
                        if let Some(bytes) = doc.asset_bytes(svg.asset) {
                            attachments.push(AiAttachment::Svg {
                                label: format!("SVG \"{name}\" ({key})"),
                                xml: String::from_utf8_lossy(&bytes).into_owned(),
                            });
                        }
                    }
                    Payload::Image(img) if image_count < MAX_SELECTED_IMAGES => {
                        if let Some(bytes) = doc.asset_bytes(img.asset) {
                            let mime = detect_image_mime(&bytes).to_string();
                            attachments.push(AiAttachment::Image {
                                label: format!("Image \"{name}\" ({key})"),
                                bytes: bytes.to_vec(),
                                mime,
                            });
                            image_count += 1;
                        }
                    }
                    _ => {}
                }
            }
        } else if total_objects == 0 {
            lines.push("Canvas is currently empty.".to_string());
        } else if total_objects <= 25 {
            let summary = inspect_document_with_options(
                doc,
                InspectOptions {
                    include_data: false,
                    include_sockets: false,
                },
            );
            if let Ok(json_str) = serde_json::to_string(&summary) {
                lines.push(format!("Board summary: {json_str}"));
            }
        }

        (lines.join("\n"), attachments)
    }

    fn build_card_commands(&self, output: &PromptAgentOutput) -> Result<Vec<Command>, String> {
        let center = self.session.context().viewport().pan();
        let summary = output.summary();
        match output {
            PromptAgentOutput::Text { text, .. } => serde_json::from_value(json!([{
                "cmd": "add_text",
                "name": summary,
                "text": text,
                "x": center.x - 160.0,
                "y": center.y - 40.0,
                "width": 320.0
            }]))
            .map_err(|e| e.to_string()),
            PromptAgentOutput::Markdown { markdown, .. } => serde_json::from_value(json!([{
                "cmd": "add_object",
                "name": summary,
                "kind": "markdown",
                "x": center.x - 190.0,
                "y": center.y - 120.0,
                "data": { "markdown": markdown, "width": 380.0, "height": 260.0 }
            }]))
            .map_err(|e| e.to_string()),
            PromptAgentOutput::Code { language, code, .. } => serde_json::from_value(json!([{
                "cmd": "add_object",
                "name": summary,
                "kind": "code_block",
                "x": center.x - 200.0,
                "y": center.y - 120.0,
                "data": { "language": language, "code": code, "width": 400.0, "height": 240.0 }
            }]))
            .map_err(|e| e.to_string()),
            PromptAgentOutput::Svg { svg, .. } => {
                let encoded = crate::ai::encode_base64(svg.as_bytes());
                serde_json::from_value(json!([{
                    "cmd": "add_svg",
                    "name": summary,
                    "bytes_base64": encoded,
                    "x": center.x - 120.0,
                    "y": center.y - 120.0,
                    "width": 240.0,
                    "height": 240.0
                }]))
                .map_err(|e| e.to_string())
            }
            PromptAgentOutput::Commands { .. } | PromptAgentOutput::Files { .. } => {
                Err("Expected card output, got command or file batch.".to_string())
            }
        }
    }

    fn execute_command_batch_with_rasterize(
        &mut self,
        summary: &str,
        raw_commands: Vec<serde_json::Value>,
        source_label: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut pending: Vec<serde_json::Value> = Vec::new();
        let mut alias_map: HashMap<String, String> = HashMap::new();

        let flush_pending = |this: &mut Self,
                             pending: &mut Vec<serde_json::Value>,
                             alias_map: &mut HashMap<String, String>,
                             cx: &mut Context<Self>|
         -> Result<(), String> {
            if pending.is_empty() {
                return Ok(());
            }
            let batch = std::mem::take(pending);
            let cmds: Vec<Command> = serde_json::from_value(serde_json::Value::Array(batch))
                .map_err(|e| format!("Invalid command batch: {e}"))?;
            let res = this
                .exec_live_commands(
                    cmds,
                    true,
                    Some(summary.to_string()),
                    Some(source_label.to_string()),
                    None,
                    false,
                    false,
                    cx,
                )
                .map_err(|(_code, err)| err)?;
            if let Some(aliases) = res.get("aliases").and_then(serde_json::Value::as_object) {
                for (k, v) in aliases {
                    if let Some(val_str) = v.as_str() {
                        alias_map.insert(k.clone(), val_str.to_string());
                    }
                }
            }
            Ok(())
        };

        for item in raw_commands {
            let is_rasterize = item
                .get("cmd")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|c| c == "rasterize_to_image");
            if is_rasterize {
                flush_pending(self, &mut pending, &mut alias_map, cx)?;
                let keys: Vec<String> = item
                    .get("keys")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(|raw| {
                                if let Some(alias) = raw.strip_prefix('$')
                                    && let Some(resolved) = alias_map.get(alias)
                                {
                                    resolved.clone()
                                } else {
                                    raw.to_string()
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let format_str = item
                    .get("format")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("png");
                let scale = item
                    .get("scale")
                    .and_then(serde_json::Value::as_f64)
                    .map(|v| v as f32)
                    .unwrap_or(2.0);
                let padding = item
                    .get("padding")
                    .and_then(serde_json::Value::as_f64)
                    .map(|v| v as f32)
                    .unwrap_or(0.0);
                let replace = item
                    .get("replace")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let custom_name = item.get("name").and_then(serde_json::Value::as_str);
                self.rasterize_keys_to_canvas_image(
                    &keys,
                    format_str,
                    scale,
                    padding,
                    replace,
                    custom_name,
                    cx,
                )?;
            } else {
                pending.push(item);
            }
        }
        flush_pending(self, &mut pending, &mut alias_map, cx)?;
        Ok(())
    }

    fn apply_direct_agent_output(
        &mut self,
        output: PromptAgentOutput,
        source_label: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let summary = output.summary().to_string();
        match output {
            PromptAgentOutput::Commands {
                summary, commands, ..
            } => {
                self.execute_command_batch_with_rasterize(&summary, commands, source_label, cx)?;
            }
            PromptAgentOutput::Files {
                caption, files, ..
            } => {
                self.prompt_palette.clear_returned_files();
                if !caption.trim().is_empty() {
                    self.prompt_palette.returned_caption = Some(caption);
                }
                self.place_returned_files(files, None, source_label, cx)?;
            }
            card => {
                let cmds = self.build_card_commands(&card)?;
                self.exec_live_commands(
                    cmds,
                    true,
                    Some(summary.clone()),
                    Some(source_label.to_string()),
                    None,
                    false,
                    false,
                    cx,
                )
                .map_err(|(_code, err)| err)?;
            }
        }
        self.prompt_palette.draft.clear();
        self.prompt_palette.error = None;
        self.prompt_palette.picking_object = false;
        self.prompt_palette.pick_hover_id = None;
        if let Some(entity) = self.prompt_palette.input.clone() {
            entity.update(cx, |s, cx| s.set_content(String::new(), 0..0, cx));
        }
        Ok(format!("Applied: {summary}"))
    }

    fn paste_and_apply_clipboard_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_palette.is_running() {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|t| !t.trim().is_empty())
        else {
            self.show_toast(SnackbarKind::Info, "Clipboard is empty", cx);
            return;
        };
        match parse_direct_agent_json_detailed(&text) {
            Ok(output) => match self.apply_direct_agent_output(output, "Clipboard JSON", cx) {
                Ok(msg) => self.show_toast(SnackbarKind::Success, msg, cx),
                Err(err) => {
                    self.prompt_palette.error = Some(err);
                    self.set_prompt_palette_draft(text, window, cx);
                }
            },
            Err(err) => {
                self.prompt_palette.error = Some(err);
                self.set_prompt_palette_draft(text, window, cx);
            }
        }
        cx.notify();
    }

    fn copy_prompt_palette_error_feedback(&mut self, cx: &mut Context<Self>) {
        let Some(err) = self.prompt_palette.error.clone() else {
            return;
        };
        let feedback = build_web_ai_error_feedback(&err, &self.prompt_palette.draft);
        cx.write_to_clipboard(ClipboardItem::new_string(feedback));
        self.show_toast(
            SnackbarKind::Success,
            "Copied error feedback (paste to Web AI to fix)",
            cx,
        );
        cx.notify();
    }

    fn copy_web_ai_system_prompt(&mut self, cx: &mut Context<Self>) {
        let pills = self
            .prompt_palette
            .input
            .as_ref()
            .map(|e| e.read(cx).inline_pills().to_vec())
            .unwrap_or_default();
        let (_prompt, referenced_keys) = expand_prompt_with_pills(&self.prompt_palette.draft, &pills);
        let (context_text, attachments) = self.build_prompt_palette_context(&referenced_keys);
        let (full_context, _images) = resolve_attachments(&context_text, &attachments);
        let system_prompt = build_web_ai_system_prompt(self.prompt_palette.scope, &full_context);
        cx.write_to_clipboard(ClipboardItem::new_string(system_prompt));
        self.show_toast(
            SnackbarKind::Success,
            "Copied System Prompt + canvas context for Web AI",
            cx,
        );
        cx.notify();
    }

    fn handle_prompt_palette_file_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_palette.is_running() {
            return;
        }
        let mut json_files = Vec::new();
        let mut text_fallback = None;
        for path in paths.paths() {
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "json" {
                json_files.push((path.clone(), meta.len()));
            } else if text_fallback.is_none() && (ext == "txt" || ext == "md") {
                text_fallback = Some((path.clone(), meta.len()));
            }
        }

        if !json_files.is_empty() {
            self.prompt_palette.error = None;
            let mut applied_count = 0usize;
            for (path, len) in json_files {
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("dropped.json")
                    .to_string();
                if len > MAX_DROP_JSON_BYTES {
                    self.prompt_palette.error = Some(format!(
                        "{file_name} is too large (max {} MB).",
                        MAX_DROP_JSON_BYTES / (1024 * 1024)
                    ));
                    cx.notify();
                    return;
                }
                let text = match std::fs::read_to_string(&path) {
                    Ok(s) => s,
                    Err(e) => {
                        self.prompt_palette.error =
                            Some(format!("Failed to read {file_name}: {e}"));
                        cx.notify();
                        return;
                    }
                };
                match parse_direct_agent_json_detailed(&text) {
                    Ok(output) => match self.apply_direct_agent_output(output, &file_name, cx) {
                        Ok(msg) => {
                            applied_count += 1;
                            self.show_toast(SnackbarKind::Success, msg, cx);
                        }
                        Err(err) => {
                            self.prompt_palette.error = Some(err);
                            self.set_prompt_palette_draft(text, window, cx);
                            return;
                        }
                    },
                    Err(err) => {
                        self.prompt_palette.error = Some(format!("{file_name}: {err}"));
                        self.set_prompt_palette_draft(text, window, cx);
                        return;
                    }
                }
            }
            if applied_count > 1 {
                self.show_toast(
                    SnackbarKind::Success,
                    format!("Applied {applied_count} JSON files via Live Bridge"),
                    cx,
                );
            }
            cx.notify();
            return;
        }

        if let Some((path, len)) = text_fallback {
            if len > MAX_DROP_JSON_BYTES {
                self.prompt_palette.error = Some(format!(
                    "Dropped file is too large (max {} MB).",
                    MAX_DROP_JSON_BYTES / (1024 * 1024)
                ));
                cx.notify();
                return;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    if let Some(output) = try_parse_direct_agent_json(&text) {
                        let file_name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("dropped")
                            .to_string();
                        match self.apply_direct_agent_output(output, &file_name, cx) {
                            Ok(msg) => self.show_toast(SnackbarKind::Success, msg, cx),
                            Err(err) => {
                                self.prompt_palette.error = Some(err);
                                self.set_prompt_palette_draft(text, window, cx);
                            }
                        }
                    } else {
                        self.set_prompt_palette_draft(text, window, cx);
                    }
                }
                Err(e) => {
                    self.prompt_palette.error = Some(format!("Failed to read dropped file: {e}"));
                }
            }
            cx.notify();
            return;
        }

        self.prompt_palette.error =
            Some("Drop a .json command file onto Prompt Palette.".to_string());
        cx.notify();
    }

    pub(crate) fn submit_prompt_palette(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_palette.is_running() {
            return;
        }
        let raw_draft = self.prompt_palette.draft.trim().to_string();
        if raw_draft.is_empty() {
            return;
        }
        if self.prompt_palette.scope == PromptAgentScope::DirectJson {
            match parse_direct_agent_json_detailed(&raw_draft) {
                Ok(direct_output) => {
                    match self.apply_direct_agent_output(direct_output, "JSON", cx) {
                        Ok(msg) => self.show_toast(SnackbarKind::Success, msg, cx),
                        Err(err) => self.prompt_palette.error = Some(err),
                    }
                }
                Err(err) => {
                    self.prompt_palette.error = Some(err);
                }
            }
            cx.notify();
            return;
        }
        let pills = self
            .prompt_palette
            .input
            .as_ref()
            .map(|e| e.read(cx).inline_pills().to_vec())
            .unwrap_or_default();
        let (prompt, referenced_keys) = expand_prompt_with_pills(&self.prompt_palette.draft, &pills);
        let prompt = prompt.trim().to_string();
        let history_entry = raw_draft.replace('\u{00A0}', " ");
        let cfg = self.ai.config.clone();
        let effective_model = self
            .prompt_palette
            .model_override
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| cfg.model.clone());
        if effective_model.trim().is_empty() {
            self.prompt_palette.error = Some(
                "Select a model in Settings → AI Providers first, or switch mode to JSON."
                    .to_string(),
            );
            cx.notify();
            return;
        }

        self.prompt_palette.ensure_store_loaded();
        self.prompt_palette.history.retain(|h| h != &history_entry);
        self.prompt_palette.history.push_back(history_entry);
        while self.prompt_palette.history.len() > MAX_HISTORY {
            self.prompt_palette.history.pop_front();
        }
        self.prompt_palette.save_store();
        self.prompt_palette.history_index = None;
        self.prompt_palette.error = None;
        self.prompt_palette.clear_returned_files();
        self.prompt_palette.picking_object = false;
        self.prompt_palette.pick_hover_id = None;

        let (context_text, attachments) = self.build_prompt_palette_context(&referenced_keys);
        let image_attachments: Vec<AiAttachment> = attachments
            .iter()
            .filter(|a| matches!(a, AiAttachment::Image { .. }))
            .cloned()
            .collect();
        let force_image = self.prompt_palette.scope == PromptAgentScope::GenerateImage
            || (self.prompt_palette.scope == PromptAgentScope::Auto
                && is_imagen_predict_model(&effective_model));
        let tools_enabled =
            !force_image && self.prompt_palette.scope != PromptAgentScope::GenerateCard;
        let system_prompt = build_canvas_agent_system_prompt(self.prompt_palette.scope);
        let model_label = short_model_label(&effective_model);
        let (task_id, cancel_flag) = self.tasks.start(
            TaskKind::AiRequest,
            "Prompt Palette",
            Some(model_label.clone()),
            None,
            true,
        );
        let model_override = self.prompt_palette.model_override.clone();

        if force_image {
            let discovered = self.ai.available_models();
            let img_model = cfg.effective_image_model(model_override.as_deref(), &discovered);
            let img_label = short_model_label(&img_model);
            let job = PromptPaletteJob {
                task_id,
                cancel_flag,
                receiver: mpsc::channel().1,
                status: format!("Generating image ({img_label})…"),
                model_label: img_label,
                attempt: 0,
                turn: 0,
                tools_enabled: false,
                executed_any_tool: false,
                returned_file_count: 0,
                last_summary: None,
                pending_tool_calls: VecDeque::new(),
                original_prompt: prompt.clone(),
                context_text,
                system_prompt,
                model_override: (!img_model.is_empty()).then_some(img_model),
                messages: Vec::new(),
                attachments: Vec::new(),
                image_attachments: image_attachments.clone(),
            };
            self.spawn_prompt_palette_image_turn(
                job,
                None,
                prompt,
                None,
                None,
                image_attachments,
                None,
                cx,
            );
        } else if tools_enabled {
            let tool_sys = build_tool_agent_system_prompt(self.prompt_palette.scope);
            let job = PromptPaletteJob {
                task_id,
                cancel_flag,
                receiver: mpsc::channel().1,
                status: format!("Thinking ({model_label})…"),
                model_label,
                attempt: 0,
                turn: 0,
                tools_enabled: true,
                executed_any_tool: false,
                returned_file_count: 0,
                last_summary: None,
                pending_tool_calls: VecDeque::new(),
                original_prompt: prompt,
                context_text,
                system_prompt,
                model_override,
                messages: vec![json!({ "role": "system", "content": tool_sys })],
                attachments,
                image_attachments,
            };
            self.spawn_prompt_palette_tool_turn(job, None, cx);
        } else {
            let job = PromptPaletteJob {
                task_id,
                cancel_flag,
                receiver: mpsc::channel().1,
                status: format!("Thinking ({model_label})…"),
                model_label,
                attempt: 0,
                turn: 0,
                tools_enabled: false,
                executed_any_tool: false,
                returned_file_count: 0,
                last_summary: None,
                pending_tool_calls: VecDeque::new(),
                original_prompt: prompt,
                context_text,
                system_prompt,
                model_override,
                messages: Vec::new(),
                attachments,
                image_attachments,
            };
            self.spawn_prompt_palette_legacy_turn(job, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_prompt_palette_image_turn(
        &mut self,
        mut job: PromptPaletteJob,
        call_id: Option<String>,
        image_prompt: String,
        name: Option<String>,
        placement: Option<(f32, f32, Option<f32>, Option<f32>)>,
        ref_images: Vec<AiAttachment>,
        model_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.ai.config.clone();
        let discovered = self.ai.available_models();
        let effective_model = cfg.effective_image_model(
            model_override.as_deref().or(job.model_override.as_deref()),
            &discovered,
        );
        let label = short_model_label(&effective_model);
        let cancel_worker = job.cancel_flag.clone();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let (_, owned_images) = resolve_attachments("", &ref_images);
            let image_inputs: Vec<_> = owned_images
                .iter()
                .map(|(b, m)| crate::ai::ImageInput {
                    bytes: b.as_slice(),
                    mime_type: m.as_str(),
                })
                .collect();
            let opts = CompleteOptions {
                model_override: (!effective_model.is_empty()).then_some(effective_model.as_str()),
                temperature: 0.4,
                think_override: None,
                response_modalities_image: true,
                cancel: Some(&cancel_worker),
            };
            let result = generate_image_with_inputs(&cfg, &image_prompt, &image_inputs, opts).map(
                |reply| PromptWorkerMsg::ImageGen {
                    call_id,
                    name,
                    placement,
                    reply,
                },
            );
            let _ = tx.send(result);
        });

        job.receiver = rx;
        job.status = format!("Generating image ({label})…");
        self.tasks
            .update_progress(job.task_id, None, Some(job.status.clone()));
        self.prompt_palette.active_job = Some(job);
        self.ensure_prompt_palette_pump(cx);
        cx.notify();
    }

    fn spawn_prompt_palette_legacy_turn(
        &mut self,
        mut job: PromptPaletteJob,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.ai.config.clone();
        let effective_model = job
            .model_override
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| cfg.model.trim())
            .to_string();
        let image_capable = is_image_capable_model(&effective_model);
        let full_user_prompt = if image_capable {
            job.original_prompt.clone()
        } else {
            format!("{}\n\nUser request:\n{}", job.context_text, job.original_prompt)
        };
        let attachments = if job.attachments.is_empty() && !job.image_attachments.is_empty() {
            job.image_attachments.clone()
        } else {
            std::mem::take(&mut job.attachments)
        };
        let system_prompt_worker = if image_capable {
            build_multimodal_fallback_system_prompt(self.prompt_palette.scope)
        } else {
            job.system_prompt.clone()
        };
        let model_override_worker = job.model_override.clone();
        let cancel_worker = job.cancel_flag.clone();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let result = (|| {
                let (combined, owned_images) = resolve_attachments(&full_user_prompt, &attachments);
                let opts = CompleteOptions {
                    model_override: model_override_worker.as_deref(),
                    temperature: 0.25,
                    think_override: None,
                    response_modalities_image: image_capable,
                    cancel: Some(&cancel_worker),
                };
                let image_inputs: Vec<_> = owned_images
                    .iter()
                    .map(|(b, m)| crate::ai::ImageInput {
                        bytes: b.as_slice(),
                        mime_type: m.as_str(),
                    })
                    .collect();
                let reply = if image_inputs.is_empty() {
                    complete_with_options(&cfg, Some(&system_prompt_worker), &combined, opts)?
                } else {
                    complete_vision_with_options(
                        &cfg,
                        Some(&system_prompt_worker),
                        &combined,
                        &image_inputs,
                        opts,
                    )?
                };
                Ok(PromptWorkerMsg::Legacy {
                    output: parse_prompt_agent_response(&reply.content),
                    files: reply.files,
                })
            })();
            let _ = tx.send(result);
        });

        job.receiver = rx;
        job.tools_enabled = false;
        job.status = format!("Thinking ({})…", job.model_label);
        self.prompt_palette.active_job = Some(job);
        self.ensure_prompt_palette_pump(cx);
        cx.notify();
    }

    fn spawn_prompt_palette_tool_turn(
        &mut self,
        mut job: PromptPaletteJob,
        status_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.ai.config.clone();
        let first_turn = job.turn == 0 && job.messages.len() <= 1;
        let base_prompt = format!("{}\n\nUser request:\n{}", job.context_text, job.original_prompt);
        let attachments = std::mem::take(&mut job.attachments);
        let mut messages_for_worker = job.messages.clone();
        let model_override_worker = job.model_override.clone();
        let cancel_worker = job.cancel_flag.clone();
        let is_ollama = cfg.provider == AiProviderKind::Ollama;
        let (tx, rx) = mpsc::channel();

        if first_turn {
            let (combined, owned_images) = resolve_attachments(&base_prompt, &attachments);
            let user_msg = if owned_images.is_empty() {
                json!({ "role": "user", "content": combined })
            } else if is_ollama {
                let encoded: Vec<String> = owned_images
                    .iter()
                    .map(|(b, _)| encode_base64(b))
                    .collect();
                json!({ "role": "user", "content": combined, "images": encoded })
            } else {
                let mut parts = vec![json!({ "type": "text", "text": combined })];
                for (b, mime) in &owned_images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": { "url": format!("data:{mime};base64,{}", encode_base64(b)) },
                    }));
                }
                json!({ "role": "user", "content": parts })
            };
            job.messages.push(user_msg.clone());
            messages_for_worker.push(user_msg);
        }

        thread::spawn(move || {
            let tools = canvas_agent_tool_definitions();
            let opts = CompleteOptions {
                model_override: model_override_worker.as_deref(),
                temperature: 0.2,
                think_override: None,
                cancel: Some(&cancel_worker),
                ..CompleteOptions::default()
            };
            let result = complete_chat_with_tools(&cfg, &messages_for_worker, &tools, opts)
                .map(PromptWorkerMsg::ToolChat);
            let _ = tx.send(result);
        });

        job.receiver = rx;
        job.turn = job.turn.saturating_add(1);
        job.status = status_override.unwrap_or_else(|| {
            if job.turn <= 1 {
                format!("Thinking ({})…", job.model_label)
            } else {
                format!("Step {}/{} ({})…", job.turn, MAX_AGENT_TURNS, job.model_label)
            }
        });
        self.prompt_palette.active_job = Some(job);
        self.ensure_prompt_palette_pump(cx);
        cx.notify();
    }

    fn execute_agent_tool_call(
        &mut self,
        call: &AiToolCall,
        model_label: &str,
        cx: &mut Context<Self>,
    ) -> (String, Option<String>) {
        let args: serde_json::Value =
            serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));

        match call.name.as_str() {
            "inspect_canvas" => {
                let mode = args
                    .get("mode")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("summary");
                let doc = self.session.document();
                let payload = match mode {
                    "spatial" => {
                        let report = analyze_spatial(doc, &SpatialOptions::default());
                        serde_json::to_string(&report).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
                    }
                    "map" => {
                        let map = render_ascii_map(doc, &MapOptions::default());
                        json!({ "ok": true, "map": map }).to_string()
                    }
                    "context" => {
                        let vp = self.session.context().viewport();
                        let center = vp.pan();
                        let wb = vp.world_bounds();
                        let visible_keys: Vec<String> = doc
                            .stack_order()
                            .into_iter()
                            .filter(|&id| doc.world_aabb(id).is_some_and(|b| b.intersects(wb)))
                            .filter_map(|id| doc.object(id).map(|o| o.key().to_string()))
                            .collect();
                        let selected: Vec<String> = self
                            .session
                            .selection()
                            .iter()
                            .filter_map(|id| doc.object(id).map(|o| o.key().to_string()))
                            .collect();
                        json!({
                            "ok": true,
                            "zoom": vp.zoom(),
                            "viewport_center": [center.x, center.y],
                            "viewport_bounds": [wb.min.x, wb.min.y, wb.max.x, wb.max.y],
                            "viewport_rect": [wb.min.x, wb.min.y, wb.width(), wb.height()],
                            "visible_count": visible_keys.len(),
                            "visible_keys": visible_keys,
                            "selected_keys": selected,
                            "total_objects": doc.iter_objects().count(),
                        })
                        .to_string()
                    }
                    "viewport" => {
                        let vp = self.session.context().viewport();
                        inspect_viewport_json(doc, &vp, true).to_string()
                    }
                    "lint" => {
                        let report = lint_document(doc, &LintOptions::default());
                        serde_json::to_string(&report)
                            .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
                    }
                    "clipboard" => {
                        let bundle = match crate::clipboard::read_clipboard_action(cx) {
                            crate::clipboard::ClipboardPasteAction::Bundle { bundle, .. } => {
                                Some(bundle)
                            }
                            _ => self.session.clipboard().cloned(),
                        };
                        duckx_core::inspect_clipboard_json(bundle.as_ref(), false).to_string()
                    }
                    _ => {
                        let summary = inspect_document_with_options(
                            doc,
                            InspectOptions {
                                include_data: false,
                                include_sockets: false,
                            },
                        );
                        serde_json::to_string(&summary)
                            .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
                    }
                };
                (payload, None)
            }
            "exec_commands" => {
                let summary = args
                    .get("summary")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("AI Edit")
                    .to_string();
                let raw_cmds = match args.get("commands").and_then(serde_json::Value::as_array) {
                    Some(arr) if !arr.is_empty() => normalize_ai_command_batch(arr.clone()),
                    Some(_) => {
                        return (
                            json!({ "ok": false, "error": "commands array is empty" }).to_string(),
                            None,
                        );
                    }
                    None => {
                        return (
                            json!({ "ok": false, "error": "Missing 'commands' array" }).to_string(),
                            None,
                        );
                    }
                };
                match self.execute_command_batch_with_rasterize(
                    &summary,
                    raw_cmds,
                    model_label,
                    cx,
                ) {
                    Ok(()) => (json!({ "ok": true, "summary": summary }).to_string(), Some(summary)),
                    Err(err) => {
                        (json!({ "ok": false, "error": err }).to_string(), None)
                    }
                }
            }
            "lint_canvas" => {
                let report = lint_document(self.session.document(), &LintOptions::default());
                let text = serde_json::to_string(&report)
                    .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
                (text, None)
            }
            "undo" => {
                let undone = self.session.undo();
                cx.notify();
                (json!({ "ok": true, "undone": undone }).to_string(), None)
            }
            "lookup_schema" => {
                let kind = args.get("kind").and_then(serde_json::Value::as_str);
                let cmd = args.get("cmd").and_then(serde_json::Value::as_str);
                let query = args.get("query").and_then(serde_json::Value::as_str);
                let payload = lookup_prompt_schema_json(cmd, kind, query);
                (payload.to_string(), None)
            }
            "rasterize_to_image" => {
                let raw_keys: Vec<String> = args
                    .get("keys")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let format_str = args
                    .get("format")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("png");
                let scale = args
                    .get("scale")
                    .and_then(serde_json::Value::as_f64)
                    .map(|v| v as f32)
                    .unwrap_or(2.0);
                let padding = args
                    .get("padding")
                    .and_then(serde_json::Value::as_f64)
                    .map(|v| v as f32)
                    .unwrap_or(0.0);
                let replace = args
                    .get("replace")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let custom_name = args.get("name").and_then(serde_json::Value::as_str);
                match self.rasterize_keys_to_canvas_image(
                    &raw_keys,
                    format_str,
                    scale,
                    padding,
                    replace,
                    custom_name,
                    cx,
                ) {
                    Ok(res) => {
                        let label = res
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("Rasterized image")
                            .to_string();
                        (res.to_string(), Some(format!("Rasterized {label}")))
                    }
                    Err(err) => (json!({ "ok": false, "error": err }).to_string(), None),
                }
            }
            "return_file" => {
                let filename = match args
                    .get("filename")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(f) => f.to_string(),
                    None => {
                        return (
                            json!({ "ok": false, "error": "Missing required 'filename'" })
                                .to_string(),
                            None,
                        );
                    }
                };
                let mime_hint = args
                    .get("mime_type")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let bytes_res = if let Some(b64) = args
                    .get("content_base64")
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    decode_base64(b64)
                } else if let Some(text) = args.get("content").and_then(serde_json::Value::as_str) {
                    Ok(text.as_bytes().to_vec())
                } else {
                    Err("Provide either 'content' (UTF-8) or 'content_base64'.".to_string())
                };
                let bytes = match bytes_res {
                    Ok(b) if !b.is_empty() => b,
                    Ok(_) => {
                        return (
                            json!({ "ok": false, "error": "File content is empty." }).to_string(),
                            None,
                        );
                    }
                    Err(err) => {
                        return (
                            json!({ "ok": false, "error": err }).to_string(),
                            None,
                        );
                    }
                };
                let mime_type = mime_hint.unwrap_or_else(|| {
                    if filename.to_ascii_lowercase().ends_with(".svg") {
                        "image/svg+xml".to_string()
                    } else if filename.to_ascii_lowercase().ends_with(".md") {
                        "text/markdown".to_string()
                    } else if filename.to_ascii_lowercase().ends_with(".json") {
                        "application/json".to_string()
                    } else if args.get("content").is_some() {
                        "text/plain".to_string()
                    } else {
                        "application/octet-stream".to_string()
                    }
                });
                let x = args.get("x").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let y = args.get("y").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let w = args.get("width").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let h = args.get("height").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let placement = match (x, y) {
                    (Some(x), Some(y)) => Some((x, y, w, h)),
                    _ => {
                        if w.is_some() || h.is_some() {
                            let c = self.session.context().viewport().pan();
                            Some((c.x, c.y, w, h))
                        } else {
                            None
                        }
                    }
                };
                let file = AiReturnedFile {
                    name: Some(filename.clone()),
                    mime_type,
                    bytes,
                };
                match self.place_returned_files(vec![file], placement, model_label, cx) {
                    Ok(recs) => {
                        let rec = recs.first();
                        let key = rec.and_then(|r| r.canvas_key.clone());
                        let placed = key.is_some();
                        let byte_len = rec.map(|r| r.bytes.len()).unwrap_or(0);
                        let summary = args
                            .get("summary")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("Returned {filename}"));
                        (
                            json!({
                                "ok": true,
                                "filename": filename,
                                "placed_on_canvas": placed,
                                "key": key,
                                "bytes": byte_len,
                            })
                            .to_string(),
                            Some(summary),
                        )
                    }
                    Err(err) => (json!({ "ok": false, "error": err }).to_string(), None),
                }
            }
            other => (
                json!({ "ok": false, "error": format!("Unknown tool: {other}") }).to_string(),
                None,
            ),
        }
    }

    pub(super) fn rasterize_keys_to_canvas_image(
        &mut self,
        raw_keys: &[String],
        format_str: &str,
        scale: f32,
        padding: f32,
        replace: bool,
        custom_name: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        use duckx_core::ops::{AddObject, NewObject, OpResult, ReplaceObjectsWithImage};
        use duckx_core::{Transform2D, Vec2};
        use duckx_render::{
            DocumentRasterOptions, RasterCompositeOptions, RasterFormat,
            collect_document_raster_items_for_export, rasterize_items_with_options,
            rasterize_output_name, resolve_rasterize_ids,
        };

        if raw_keys.is_empty() {
            return Err("Provide at least one key or selector in `keys`".to_string());
        }
        let format = match format_str.trim().to_ascii_lowercase().as_str() {
            "" | "png" => RasterFormat::Png,
            "jpeg" | "jpg" => RasterFormat::Jpeg,
            "webp" => RasterFormat::WebP,
            other => {
                return Err(format!(
                    "Unsupported raster format `{other}` (expected png, jpeg, or webp)"
                ));
            }
        };
        let scale = scale.clamp(0.25, 8.0);
        let padding = padding.clamp(0.0, 512.0);
        let doc = self.session.document();
        let mut raw_ids = Vec::new();
        for raw in raw_keys {
            if let Some(id) = doc.object_by_key(raw) {
                raw_ids.push(id);
            } else {
                let matched = duckx_core::resolve_object_reference(doc, raw);
                if matched.is_empty() {
                    return Err(format!("No object matching `{raw}`"));
                }
                raw_ids.extend(matched);
            }
        }
        let target_ids = resolve_rasterize_ids(doc, raw_ids);
        if target_ids.is_empty() {
            return Err("Nothing rasterizable in the requested objects".to_string());
        }
        let opts = DocumentRasterOptions {
            format,
            extra_fonts: &[],
            scale: Some(scale),
            padding,
            background: None,
            include_cards_and_frames: true,
            ..DocumentRasterOptions::default()
        };
        let collected = collect_document_raster_items_for_export(doc, &target_ids, &opts, |asset| {
            self.images.decoded(asset).cloned()
        })?;
        if collected.items.is_empty() {
            return Err("Nothing rasterizable in the requested objects".to_string());
        }
        let extra_fonts: &[duckx_render::RasterTextFont] = if collected.has_text {
            super::rasterize::collect_bundled_fonts(cx)
        } else {
            &[]
        };
        let output = rasterize_items_with_options(
            &collected.items,
            format,
            extra_fonts,
            &RasterCompositeOptions {
                scale: Some(scale),
                padding,
                background: None,
            },
        )?;

        let width = output.world_bounds.width().max(1.0);
        let height = output.world_bounds.height().max(1.0);
        let pixel_width = output.pixel_width;
        let pixel_height = output.pixel_height;
        let byte_len = output.encoded_bytes.len();
        let name_refs: Vec<&str> = collected.names.iter().map(String::as_str).collect();
        let name = custom_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| rasterize_output_name(&name_refs, format));
        let transform = Transform2D {
            translation: if replace {
                Vec2::new(output.world_bounds.min.x, output.world_bounds.min.y)
            } else {
                Vec2::new(output.world_bounds.max.x + 24.0, output.world_bounds.min.y)
            },
            rotation: 0.0,
            scale: Vec2::new(1.0, 1.0),
        };
        let parent = collected.common_parent;
        let op_res = if replace {
            self.session.exec(ReplaceObjectsWithImage {
                name: name.clone(),
                width,
                height,
                bytes: output.encoded_bytes,
                transform,
                parent,
                remove_ids: target_ids,
            })
        } else {
            self.session.exec(AddObject {
                name: name.clone(),
                object: NewObject::Image {
                    width,
                    height,
                    bytes: output.encoded_bytes,
                },
                transform,
                parent,
            })
        };
        let created_id = match op_res {
            OpResult::Done(id) => id,
            OpResult::Rejected(r) => return Err(format!("Failed to place rasterized image: {r:?}")),
        };
        let key = self
            .session
            .document()
            .object(created_id)
            .map(|o| o.key().to_string())
            .unwrap_or_default();
        cx.notify();
        Ok(json!({
            "ok": true,
            "key": key,
            "name": name,
            "format": format_str.trim().to_ascii_lowercase(),
            "pixel_width": pixel_width,
            "pixel_height": pixel_height,
            "world_size": [width, height],
            "bytes": byte_len,
            "replaced": replace,
        }))
    }

    fn spawn_prompt_palette_repair(
        &mut self,
        mut job: PromptPaletteJob,
        bad_commands: &[serde_json::Value],
        error_msg: &str,
        cx: &mut Context<Self>,
    ) {
        if job.cancel_flag.load(Ordering::Relaxed) {
            self.tasks.mark_cancelled(job.task_id, None);
            cx.notify();
            return;
        }
        let cfg = self.ai.config.clone();
        let repair_prompt = build_command_repair_prompt(&job.original_prompt, bad_commands, error_msg);
        let system_prompt_worker = job.system_prompt.clone();
        let model_override_worker = job.model_override.clone();
        let cancel_worker = job.cancel_flag.clone();
        let (tx, rx) = mpsc::channel();

        self.tasks.update_progress(
            job.task_id,
            None,
            Some("Fixing command…".to_string()),
        );

        thread::spawn(move || {
            let result = (|| {
                let opts = CompleteOptions {
                    model_override: model_override_worker.as_deref(),
                    temperature: 0.1,
                    think_override: None,
                    cancel: Some(&cancel_worker),
                    ..CompleteOptions::default()
                };
                let reply =
                    complete_with_options(&cfg, Some(&system_prompt_worker), &repair_prompt, opts)?;
                Ok(PromptWorkerMsg::Legacy {
                    output: parse_prompt_agent_response(&reply.content),
                    files: reply.files,
                })
            })();
            let _ = tx.send(result);
        });

        job.receiver = rx;
        job.status = format!("Fixing command ({})…", job.model_label);
        job.attempt = job.attempt.saturating_add(1);
        self.prompt_palette.active_job = Some(job);
        self.ensure_prompt_palette_pump(cx);
        cx.notify();
    }

    fn ensure_prompt_palette_pump(&mut self, cx: &mut Context<Self>) {
        if self.prompt_palette.pump {
            return;
        }
        self.prompt_palette.pump = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| this.poll_prompt_palette_job(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_prompt_palette_job(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(job) = self.prompt_palette.active_job.as_ref() else {
            self.prompt_palette.pump = false;
            return false;
        };
        if job.cancel_flag.load(Ordering::Relaxed) {
            self.cancel_prompt_palette(cx);
            return false;
        }
        match job.receiver.try_recv() {
            Ok(outcome) => {
                let job = self.prompt_palette.active_job.take().unwrap();
                self.prompt_palette.pump = false;
                self.finish_prompt_palette_job(job, outcome, cx);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                let job = self.prompt_palette.active_job.take().unwrap();
                self.prompt_palette.pump = false;
                self.tasks.fail(job.task_id, "AI worker exited");
                self.prompt_palette.error = Some("AI worker exited unexpectedly.".to_string());
                cx.notify();
                false
            }
        }
    }

    fn collect_reference_images_for_keys(
        &self,
        keys: &[String],
        fallback: &[AiAttachment],
    ) -> Vec<AiAttachment> {
        if keys.is_empty() {
            return fallback.to_vec();
        }
        let doc = self.session.document();
        let mut out = Vec::new();
        for key in keys {
            if let Some(id) = doc.object_by_key(key.trim())
                && let Some(Payload::Image(img)) = doc.object_payload(id)
                && let Some(bytes) = doc.asset_bytes(img.asset)
            {
                let mime = detect_image_mime(&bytes).to_string();
                let label = doc
                    .object(id)
                    .map(|o| o.name().to_string())
                    .unwrap_or_else(|| key.clone());
                out.push(AiAttachment::Image {
                    label,
                    bytes: bytes.to_vec(),
                    mime,
                });
            }
        }
        out
    }

    fn clear_prompt_palette_after_success(&mut self, cx: &mut Context<Self>) {
        self.prompt_palette.draft.clear();
        self.prompt_palette.error = None;
        if let Some(entity) = self.prompt_palette.input.clone() {
            entity.update(cx, |s, cx| s.set_content(String::new(), 0..0, cx));
        }
    }

    fn process_pending_tool_calls(
        &mut self,
        mut job: PromptPaletteJob,
        cx: &mut Context<Self>,
    ) {
        let mut last_tool_name = String::new();
        while let Some(call) = job.pending_tool_calls.pop_front() {
            if call.name == "generate_image" {
                let args: serde_json::Value =
                    serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));
                let prompt = args
                    .get("prompt")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                if prompt.is_empty() {
                    job.messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": json!({ "ok": false, "error": "Missing required 'prompt'" }).to_string(),
                    }));
                    continue;
                }
                let name = args
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let ref_keys: Vec<String> = args
                    .get("reference_keys")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let ref_images =
                    self.collect_reference_images_for_keys(&ref_keys, &job.image_attachments);
                let model_override = args
                    .get("model")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let x = args.get("x").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let y = args.get("y").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let w = args.get("width").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let h = args.get("height").and_then(serde_json::Value::as_f64).map(|v| v as f32);
                let placement = match (x, y) {
                    (Some(x), Some(y)) => Some((x, y, w, h)),
                    _ => {
                        if w.is_some() || h.is_some() {
                            let c = self.session.context().viewport().pan();
                            Some((c.x, c.y, w, h))
                        } else {
                            None
                        }
                    }
                };
                self.spawn_prompt_palette_image_turn(
                    job,
                    Some(call.id),
                    prompt,
                    name,
                    placement,
                    ref_images,
                    model_override,
                    cx,
                );
                return;
            }

            last_tool_name = call.name.clone();
            let (tool_result, executed_summary) =
                self.execute_agent_tool_call(&call, &job.model_label, cx);
            if let Some(s) = executed_summary {
                job.executed_any_tool = true;
                if call.name == "return_file" {
                    job.returned_file_count = job.returned_file_count.saturating_add(1);
                }
                job.last_summary = Some(s);
            }
            job.messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": tool_result,
            }));
        }

        if job.turn < MAX_AGENT_TURNS && !job.cancel_flag.load(Ordering::Relaxed) {
            let next_step = job.turn.saturating_add(1);
            let status = if last_tool_name.is_empty() {
                format!("Step {next_step}/{MAX_AGENT_TURNS} ({})…", job.model_label)
            } else {
                format!(
                    "Step {next_step}/{MAX_AGENT_TURNS} · {last_tool_name} ({})…",
                    job.model_label
                )
            };
            self.tasks
                .update_progress(job.task_id, None, Some(status.clone()));
            self.spawn_prompt_palette_tool_turn(job, Some(status), cx);
            return;
        }

        if job.executed_any_tool || job.returned_file_count > 0 {
            let summary = job
                .last_summary
                .take()
                .unwrap_or_else(|| "AI completed".to_string());
            self.tasks.complete(job.task_id, Some(summary.clone()));
            self.clear_prompt_palette_after_success(cx);
            self.show_toast(SnackbarKind::Success, format!("Applied: {summary}"), cx);
        } else {
            let err = "AI finished all steps without making any canvas changes or returning files.".to_string();
            self.tasks.fail(job.task_id, err.clone());
            self.prompt_palette.error = Some(err);
        }
        cx.notify();
    }

    fn finish_prompt_palette_job(
        &mut self,
        mut job: PromptPaletteJob,
        outcome: Result<PromptWorkerMsg, String>,
        cx: &mut Context<Self>,
    ) {
        let msg = match outcome {
            Ok(m) => m,
            Err(err) => {
                if err == "Cancelled" {
                    self.tasks.mark_cancelled(job.task_id, None);
                } else {
                    self.tasks.fail(job.task_id, err.clone());
                    self.prompt_palette.error = Some(err);
                }
                cx.notify();
                return;
            }
        };

        let output = match msg {
            PromptWorkerMsg::ImageGen {
                call_id,
                name,
                placement,
                mut reply,
            } => {
                if let Some(custom_name) = name
                    && let Some(first) = reply.files.first_mut()
                {
                    first.name = Some(custom_name);
                }
                let caption = reply.content.trim().to_string();
                let placed = self.place_returned_files(
                    reply.files,
                    placement,
                    &job.model_label,
                    cx,
                );
                match placed {
                    Ok(recs) if !recs.is_empty() => {
                        job.executed_any_tool = true;
                        job.returned_file_count = job.returned_file_count.saturating_add(recs.len());
                        if !caption.is_empty() {
                            self.prompt_palette.returned_caption = Some(caption.clone());
                        }
                        let first_key = recs.first().and_then(|r| r.canvas_key.clone());
                        let first_name = recs
                            .first()
                            .map(|r| r.filename.clone())
                            .unwrap_or_else(|| "AI Image".to_string());
                        let summary = format!("Generated {first_name}");
                        job.last_summary = Some(summary.clone());
                        if let Some(cid) = call_id {
                            job.messages.push(json!({
                                "role": "tool",
                                "tool_call_id": cid,
                                "content": json!({
                                    "ok": true,
                                    "filename": first_name,
                                    "key": first_key,
                                    "count": recs.len(),
                                    "caption": caption,
                                })
                                .to_string(),
                            }));
                            self.process_pending_tool_calls(job, cx);
                            return;
                        }
                        self.tasks.complete(job.task_id, Some(summary.clone()));
                        self.clear_prompt_palette_after_success(cx);
                        self.show_toast(SnackbarKind::Success, summary, cx);
                        cx.notify();
                        return;
                    }
                    Ok(_) => {
                        let err = "Image model returned no image bytes.".to_string();
                        if let Some(cid) = call_id {
                            job.messages.push(json!({
                                "role": "tool",
                                "tool_call_id": cid,
                                "content": json!({ "ok": false, "error": err }).to_string(),
                            }));
                            self.process_pending_tool_calls(job, cx);
                            return;
                        }
                        self.tasks.fail(job.task_id, err.clone());
                        self.prompt_palette.error = Some(err);
                        cx.notify();
                        return;
                    }
                    Err(err) => {
                        if let Some(cid) = call_id {
                            job.messages.push(json!({
                                "role": "tool",
                                "tool_call_id": cid,
                                "content": json!({ "ok": false, "error": err }).to_string(),
                            }));
                            self.process_pending_tool_calls(job, cx);
                            return;
                        }
                        self.tasks.fail(job.task_id, err.clone());
                        self.prompt_palette.error = Some(err);
                        cx.notify();
                        return;
                    }
                }
            }
            PromptWorkerMsg::ToolChat(AiToolChatReply::ToolsUnsupported) => {
                self.spawn_prompt_palette_legacy_turn(job, cx);
                return;
            }
            PromptWorkerMsg::ToolChat(AiToolChatReply::ToolCalls {
                assistant_message,
                calls,
                files,
                ..
            }) => {
                if !files.is_empty()
                    && let Ok(recs) = self.place_returned_files(files, None, &job.model_label, cx)
                    && !recs.is_empty()
                {
                    job.executed_any_tool = true;
                    job.returned_file_count = job.returned_file_count.saturating_add(recs.len());
                    job.last_summary = Some(format!("Returned {} file(s)", recs.len()));
                }
                job.messages.push(assistant_message);
                job.pending_tool_calls.extend(calls);
                self.process_pending_tool_calls(job, cx);
                return;
            }
            PromptWorkerMsg::ToolChat(AiToolChatReply::Text(reply)) => {
                if !reply.files.is_empty()
                    && let Ok(recs) =
                        self.place_returned_files(reply.files, None, &job.model_label, cx)
                    && !recs.is_empty()
                {
                    job.executed_any_tool = true;
                    job.returned_file_count = job.returned_file_count.saturating_add(recs.len());
                    if !reply.content.trim().is_empty() {
                        self.prompt_palette.returned_caption =
                            Some(reply.content.trim().to_string());
                    }
                    if job.last_summary.is_none() {
                        job.last_summary = Some(format!("Returned {} file(s)", recs.len()));
                    }
                }
                if job.executed_any_tool || job.returned_file_count > 0 {
                    let summary = if reply.content.trim().is_empty() {
                        job.last_summary
                            .take()
                            .unwrap_or_else(|| "AI completed".to_string())
                    } else {
                        reply.content.trim().to_string()
                    };
                    self.tasks.complete(job.task_id, Some(summary.clone()));
                    self.clear_prompt_palette_after_success(cx);
                    self.show_toast(SnackbarKind::Success, summary, cx);
                    cx.notify();
                    return;
                }
                if reply.content.trim().is_empty() {
                    let err = "AI returned an empty response with no canvas changes or files. If you expected an image or file, choose an image-capable model or set Image Model in Settings → AI Providers."
                        .to_string();
                    self.tasks.fail(job.task_id, err.clone());
                    self.prompt_palette.error = Some(err);
                    cx.notify();
                    return;
                }
                parse_prompt_agent_response(&reply.content)
            }
            PromptWorkerMsg::Legacy { output, files } => {
                if !files.is_empty() {
                    match self.place_returned_files(files, None, &job.model_label, cx) {
                        Ok(recs) if !recs.is_empty() => {
                            let caption = match &output {
                                PromptAgentOutput::Text { text, .. } => text.trim().to_string(),
                                _ => String::new(),
                            };
                            if !caption.is_empty() {
                                self.prompt_palette.returned_caption = Some(caption.clone());
                            }
                            if matches!(output, PromptAgentOutput::Text { .. }) {
                                let summary = if !caption.is_empty() {
                                    caption
                                } else {
                                    format!("Returned {} file(s)", recs.len())
                                };
                                self.tasks.complete(job.task_id, Some(summary.clone()));
                                self.clear_prompt_palette_after_success(cx);
                                self.show_toast(SnackbarKind::Success, summary, cx);
                                cx.notify();
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            self.tasks.fail(job.task_id, err.clone());
                            self.prompt_palette.error = Some(err);
                            cx.notify();
                            return;
                        }
                    }
                }
                output
            }
        };

        if let PromptAgentOutput::Files {
            summary,
            caption,
            files,
        } = output
        {
            if !caption.trim().is_empty() {
                self.prompt_palette.returned_caption = Some(caption);
            }
            match self.place_returned_files(files, None, &job.model_label, cx) {
                Ok(recs) if !recs.is_empty() => {
                    self.tasks.complete(job.task_id, Some(summary.clone()));
                    self.clear_prompt_palette_after_success(cx);
                    self.show_toast(SnackbarKind::Success, format!("Applied: {summary}"), cx);
                }
                Ok(_) => {
                    let err = "AI returned no file bytes.".to_string();
                    self.tasks.fail(job.task_id, err.clone());
                    self.prompt_palette.error = Some(err);
                }
                Err(err) => {
                    self.tasks.fail(job.task_id, err.clone());
                    self.prompt_palette.error = Some(err);
                }
            }
            cx.notify();
            return;
        }

        if matches!(&output, PromptAgentOutput::Text { text, .. } if text.trim().is_empty()) {
            let err = "AI returned an empty response with no canvas changes or files. If you expected an image or file, choose an image-capable model or set Image Model in Settings → AI Providers."
                .to_string();
            self.tasks.fail(job.task_id, err.clone());
            self.prompt_palette.error = Some(err);
            cx.notify();
            return;
        }

        let summary = output.summary().to_string();
        let raw_commands_for_repair = match &output {
            PromptAgentOutput::Commands { commands, .. } => Some(commands.clone()),
            _ => None,
        };
        let commands_res: Result<Vec<Command>, String> = match &output {
            PromptAgentOutput::Commands { commands, .. } => {
                serde_json::from_value(serde_json::Value::Array(commands.clone()))
                    .map_err(|e| format!("Invalid AI command batch: {e}"))
            }
            card => self.build_card_commands(card),
        };

        let commands = match commands_res {
            Ok(cmds) => cmds,
            Err(err) => {
                if job.attempt == 0
                    && let Some(bad_cmds) = raw_commands_for_repair.as_deref()
                {
                    self.spawn_prompt_palette_repair(job, bad_cmds, &err, cx);
                    return;
                }
                self.tasks.fail(job.task_id, err.clone());
                self.prompt_palette.error = Some(err);
                cx.notify();
                return;
            }
        };

        match self.exec_live_commands(
            commands,
            true,
            Some(summary.clone()),
            Some(job.model_label.clone()),
            None,
            false,
            false,
            cx,
        ) {
            Ok(_) => {
                self.tasks.complete(job.task_id, Some(summary.clone()));
                self.prompt_palette.draft.clear();
                self.prompt_palette.error = None;
                if let Some(entity) = self.prompt_palette.input.clone() {
                    entity.update(cx, |s, cx| s.set_content(String::new(), 0..0, cx));
                }
                self.show_toast(SnackbarKind::Success, format!("Applied: {summary}"), cx);
            }
            Err((_code, err)) => {
                if job.attempt == 0
                    && let Some(bad_cmds) = raw_commands_for_repair.as_deref()
                {
                    self.spawn_prompt_palette_repair(job, bad_cmds, &err, cx);
                    return;
                }
                self.tasks.fail(job.task_id, err.clone());
                self.prompt_palette.error = Some(err);
            }
        }
        cx.notify();
    }

    pub(super) fn prompt_palette_overlay(
        &mut self,
        theme: &Theme,
        density: Density,
        stage_size: Size<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.prompt_palette.is_open() {
            return None;
        }

        let input_entity = self.ensure_prompt_palette_input(cx);
        let stage_w: f32 = stage_size.width.into();
        let dock_w =
            chrome_layout::tool_dock_width(theme.frame.large.padding, density.sizes().icon_button);
        let right_reserve = if self.chrome.assets_open { 260.0 } else { 24.0 };
        let avail_w = (stage_w - dock_w - right_reserve - chrome_layout::CHROME_GAP * 4.0)
            .max(PALETTE_MIN_W);
        let palette_w = avail_w.min(PALETTE_MAX_W);
        let bottom_offset =
            chrome_layout::CHROME_GAP * 2.0 + density.sizes().button_sm + 6.0;

        let is_json_mode = self.prompt_palette.scope == PromptAgentScope::DirectJson;
        let is_image_mode = self.prompt_palette.scope == PromptAgentScope::GenerateImage;
        let selected_count = self.session.selection().len();
        let placeholder = if is_json_mode {
            "Paste Duckx JSON or drop .json file here…  (Enter to apply via Live Bridge)"
                .to_string()
        } else if is_image_mode {
            "Describe an image to generate (pick/select canvas images as references)…"
                .to_string()
        } else if selected_count > 0 {
            format!(
                "Ask AI about {selected_count} selected object(s)…  (Enter to run · Shift+Enter newline)"
            )
        } else {
            "Ask AI to draw, layout, or generate on canvas…  (Enter to run · Shift+Enter newline)"
                .to_string()
        };

        let mut paint = TextPaint::default();
        paint.color = to_hsla(theme.text.primary);
        paint.font_size = px(theme.typography.base);
        paint.line_height = px((theme.typography.base * 1.45).round());
        paint.padding_x = px(12.0);
        paint.padding_y = px(10.0);
        let input_focused = input_entity.read(cx).focus_handle.is_focused(window);
        let input_focus_click = input_entity.read(cx).focus_handle.clone();
        input_entity.update(cx, |s, _cx| {
            s.appearance = paint.clone();
            s.placeholder = Some(placeholder.into());
            s.placeholder_color = Some(to_hsla(theme.text.muted));
            s.caret_color = Some(to_hsla(theme.accent));
        });

        let running = self.prompt_palette.is_running();
        let draft_empty = self.prompt_palette.draft.trim().is_empty();
        let active_model = self
            .prompt_palette
            .model_override
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| self.ai.config.model.clone());
        let model_pill_label = short_model_label(&active_model);

        let mut model_items = Vec::new();
        model_items.push(DropdownItem::Option(
            DropdownOption::new(MODEL_DEFAULT_ID, format!("Default ({})", short_model_label(&self.ai.config.model))),
        ));
        for m in self.ai.available_models() {
            model_items.push(DropdownItem::Option(DropdownOption::new(m.clone(), m)));
        }
        model_items.push(DropdownItem::Option(
            DropdownOption::new(MODEL_REFRESH_ID, "Refresh models…").icon("refresh"),
        ));
        model_items.push(DropdownItem::Option(
            DropdownOption::new(MODEL_SETTINGS_ID, "AI Settings…").icon("settings"),
        ));
        let selected_model_id = self
            .prompt_palette
            .model_override
            .clone()
            .unwrap_or_else(|| MODEL_DEFAULT_ID.to_string());

        let scope_label = match self.prompt_palette.scope {
            PromptAgentScope::Auto if selected_count > 0 => format!("Auto · {selected_count}"),
            PromptAgentScope::Auto => "Auto · Canvas".to_string(),
            PromptAgentScope::CanvasCommands => "Commands".to_string(),
            PromptAgentScope::GenerateCard => "Card".to_string(),
            PromptAgentScope::GenerateImage => "Image".to_string(),
            PromptAgentScope::DirectJson => "JSON".to_string(),
        };
        let scope_items: Vec<DropdownItem> = PromptAgentScope::ALL
            .iter()
            .map(|s| DropdownItem::Option(DropdownOption::new(s.as_str(), s.label())))
            .collect();

        let view_model = cx.entity();
        let view_scope = cx.entity();
        let view_action = cx.entity();
        let view_err = cx.entity();
        let view_key = cx.entity();
        let view_recent_btn = cx.entity();
        let view_recent_close = cx.entity();
        let view_recent_clear = cx.entity();
        let view_recent_item = cx.entity();
        let view_presets_btn = cx.entity();
        let view_presets_close = cx.entity();
        let view_presets_save = cx.entity();
        let view_presets_item = cx.entity();
        let view_presets_del = cx.entity();
        let view_pick_btn = cx.entity();
        let view_pick_cancel = cx.entity();
        let view_copy_prompt = cx.entity();
        let view_paste_json = cx.entity();
        let view_drop = cx.entity();
        let picking = self.prompt_palette.is_picking();
        let direct_json = if is_json_mode
            && !running
            && self.prompt_palette.error.is_none()
            && !picking
            && !draft_empty
        {
            try_parse_direct_agent_json(&self.prompt_palette.draft)
        } else {
            None
        };

        let chars_per_line = ((palette_w - 48.0) / (theme.typography.base * 0.56))
            .max(24.0) as usize;
        let est_lines = if self.prompt_palette.draft.is_empty() {
            1usize
        } else {
            self.prompt_palette
                .draft
                .split('\n')
                .map(|line| line.chars().count().div_ceil(chars_per_line).max(1))
                .sum::<usize>()
        };
        let line_h_f32: f32 = paint.line_height.into();
        let box_h = (est_lines as f32 * line_h_f32 + 20.0).clamp(INPUT_MIN_H, INPUT_MAX_H);
        let input_area = div()
            .w_full()
            .h(px(box_h))
            .rounded(px(theme.frame.medium.radius))
            .bg(to_hsla(theme.field.bg))
            .border_1()
            .border_color(to_hsla(if input_focused {
                theme.accent
            } else {
                theme.field.border
            }))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.focus(&input_focus_click, cx);
            })
            .child(input_entity);

        let status_island: Option<AnyElement> =
            if let Some(job) = &self.prompt_palette.active_job {
                Some(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .width(px(palette_w))
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .overflow_hidden()
                                        .child(
                                            Icon::new("sparkles")
                                                .size(px(14.0))
                                                .color(theme.accent),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(
                                                    UiText::new(job.status.clone())
                                                        .sm()
                                                        .color(theme.text.secondary)
                                                        .theme(theme.clone()),
                                                ),
                                        ),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(
                                        ProgressBar::indeterminate_auto("prompt-palette-progress")
                                            .theme(theme.clone())
                                            .density(density),
                                    ),
                                ),
                        )
                        .into_any_element(),
                )
            } else if let Some(err) = &self.prompt_palette.error {
                let view_err_copy = view_err.clone();
                Some(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .width(px(palette_w))
                        .row()
                        .align_center()
                        .justify_between()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(6.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Icon::new("alert-circle")
                                        .size(px(14.0))
                                        .color(theme.status.error),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(
                                            UiText::new(err.clone())
                                                .sm()
                                                .color(theme.status.error)
                                                .theme(theme.clone()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    Button::icon_square("copy")
                                        .id("prompt-palette-copy-err-feedback")
                                        .small()
                                        .variant(ButtonVariant::Secondary)
                                        .tooltip("Copy error feedback for Web AI")
                                        .on_click(move |_, cx| {
                                            view_err_copy.update(cx, |this, cx| {
                                                this.copy_prompt_palette_error_feedback(cx);
                                            });
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                )
                                .child(
                                    Button::icon_square("x")
                                        .id("prompt-palette-dismiss-err")
                                        .small()
                                        .on_click(move |_, cx| {
                                            view_err.update(cx, |this, cx| {
                                                this.prompt_palette.error = None;
                                                cx.notify();
                                            });
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        )
                        .into_any_element(),
                )
            } else if picking {
                Some(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .width(px(palette_w))
                        .row()
                        .align_center()
                        .justify_between()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(6.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Icon::new("pointer-plus")
                                        .size(px(14.0))
                                        .color(theme.accent),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(
                                            UiText::new("Click an object on canvas to reference (Shift+Click for multiple)")
                                                .sm()
                                                .color(theme.text.secondary)
                                                .theme(theme.clone()),
                                        ),
                                ),
                        )
                        .child(
                            Button::icon_square("x")
                                .id("prompt-palette-pick-cancel")
                                .small()
                                .tooltip("Cancel Pick (Esc)")
                                .on_click(move |window, cx| {
                                    view_pick_cancel.update(cx, |this, cx| {
                                        this.cancel_prompt_palette_pick(window, cx);
                                    });
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                        .into_any_element(),
                )
            } else if let Some(ref parsed) = direct_json {
                let status_label = match parsed {
                    PromptAgentOutput::Commands { commands, .. } => {
                        format!(
                            "JSON batch ready ({} command{}) · Enter to apply via Live Bridge",
                            commands.len(),
                            if commands.len() == 1 { "" } else { "s" }
                        )
                    }
                    card => format!(
                        "JSON card ready ({}) · Enter to place on canvas",
                        card.summary()
                    ),
                };
                Some(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .width(px(palette_w))
                        .row()
                        .align_center()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(6.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Icon::new("json")
                                        .size(px(14.0))
                                        .color(theme.accent),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(
                                            UiText::new(status_label)
                                                .sm()
                                                .color(theme.text.secondary)
                                                .theme(theme.clone()),
                                        ),
                                ),
                        )
                        .into_any_element(),
                )
            } else {
                None
            };

        let mut shell = Frame::large()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .width(px(palette_w))
            .theme(theme.clone())
            .density(density)
            .child(input_area);

        let model_pill = Dropdown::from_items(
            "prompt-palette-model",
            model_items,
            Some(selected_model_id.into()),
        )
        .placeholder(model_pill_label)
        .icon("sparkles")
        .compact()
            .on_select(move |val, _window, cx| {
                view_model.update(cx, |this, cx| {
                    match val.as_ref() {
                        MODEL_REFRESH_ID => this.start_ai_connection_test(cx),
                        MODEL_SETTINGS_ID => {
                            this.themes.settings_tab = gpui_duckx::SettingsTab::Ai;
                            this.chrome.settings_open = true;
                            this.maybe_auto_probe_ai_provider(cx);
                            cx.notify();
                        }
                        MODEL_DEFAULT_ID => {
                            this.prompt_palette.model_override = None;
                            cx.notify();
                        }
                        other => {
                            this.prompt_palette.model_override = Some(other.to_string());
                            cx.notify();
                        }
                    }
                });
            })
            .theme(theme.clone())
            .density(density);

        let scope_pill = Dropdown::from_items(
            "prompt-palette-scope",
            scope_items,
            Some(self.prompt_palette.scope.as_str().into()),
        )
        .placeholder(scope_label)
        .icon(if is_json_mode {
            "json"
        } else if is_image_mode {
            "photo"
        } else if selected_count > 0 {
            "layers-linked"
        } else {
            "wand"
        })
        .compact()
            .on_select(move |val, _window, cx| {
                if let Some(next) = PromptAgentScope::parse(val.as_ref()) {
                    view_scope.update(cx, |this, cx| {
                        this.prompt_palette.scope = next;
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let action_btn = if running {
            Button::icon_square("player-stop")
                .id("prompt-palette-stop")
                .small()
                .variant(ButtonVariant::Secondary)
                .tooltip("Cancel AI Request (Esc)")
                .on_click(move |_, cx| {
                    view_action.update(cx, |this, cx| this.cancel_prompt_palette(cx));
                })
                .theme(theme.clone())
                .density(density)
        } else {
            Button::icon_square("arrow-up")
                .id("prompt-palette-send")
                .small()
                .variant(ButtonVariant::Primary)
                .disabled(draft_empty)
                .tooltip(if is_json_mode {
                    "Apply JSON via Live Bridge (Enter)"
                } else {
                    "Run Prompt (Enter)"
                })
                .on_click(move |window, cx| {
                    view_action.update(cx, |this, cx| this.submit_prompt_palette(window, cx));
                })
                .theme(theme.clone())
                .density(density)
        };

        let recent_open = self.prompt_palette.recent_open;
        let presets_open = self.prompt_palette.presets_open;
        let recent_items: Vec<String> = self
            .prompt_palette
            .history
            .iter()
            .rev()
            .take(MAX_RECENT_VISIBLE)
            .cloned()
            .collect();
        let user_presets: Vec<PromptPreset> = self.prompt_palette.presets.clone();
        let draft_for_save = self.prompt_palette.draft.trim().to_string();

        let recent_trigger = Button::icon_square("history")
            .id("prompt-palette-recent")
            .small()
            .variant(ButtonVariant::Secondary)
            .tooltip("Recent Prompts")
            .on_click(move |_, cx| {
                view_recent_btn.update(cx, |this, cx| {
                    this.prompt_palette.ensure_store_loaded();
                    this.prompt_palette.recent_open = !this.prompt_palette.recent_open;
                    if this.prompt_palette.recent_open {
                        this.prompt_palette.presets_open = false;
                    }
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density);

        let mut recent_pop = Popover::new("prompt-palette-recent-popover")
            .open(recent_open)
            .placement(PopoverPlacement::TopLeft)
            .width(px(300.0))
            .col()
            .trigger(recent_trigger)
            .on_close(move |_, cx| {
                view_recent_close.update(cx, |this, cx| {
                    if this.prompt_palette.recent_open {
                        this.prompt_palette.recent_open = false;
                        cx.notify();
                    }
                });
            })
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .pb(px(4.0))
                    .child(
                        UiText::new("Recent Prompts")
                            .sm()
                            .color(theme.text.secondary)
                            .theme(theme.clone()),
                    )
                    .when(!recent_items.is_empty(), |el| {
                        el.child(
                            Button::new("Clear")
                                .id("prompt-palette-recent-clear")
                                .small()
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, cx| {
                                    view_recent_clear.update(cx, |this, cx| {
                                        this.prompt_palette.history.clear();
                                        this.prompt_palette.history_index = None;
                                        this.prompt_palette.save_store();
                                        cx.notify();
                                    });
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                    }),
            );
        if recent_items.is_empty() {
            recent_pop = recent_pop.child(
                div()
                    .px(px(8.0))
                    .py(px(8.0))
                    .child(
                        UiText::new("No recent prompts yet")
                            .sm()
                            .color(theme.text.muted)
                            .theme(theme.clone()),
                    ),
            );
        } else {
            for (idx, item) in recent_items.into_iter().enumerate() {
                let label = short_preset_title(&item);
                let val = item.clone();
                let view = view_recent_item.clone();
                recent_pop = recent_pop.child(
                    div()
                        .id(gpui::SharedString::from(format!("prompt-recent-{idx}")))
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(theme.frame.small.radius))
                        .cursor_pointer()
                        .hover(|s| s.bg(to_hsla(theme.field.bg)))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            let next = val.clone();
                            view.update(cx, |this, cx| {
                                this.prompt_palette.recent_open = false;
                                this.set_prompt_palette_draft(next, window, cx);
                            });
                        })
                        .child(
                            UiText::new(label)
                                .sm()
                                .color(theme.text.primary)
                                .theme(theme.clone()),
                        ),
                );
            }
        }

        let presets_trigger = Button::icon_square("bookmarks")
            .id("prompt-palette-presets")
            .small()
            .variant(ButtonVariant::Secondary)
            .tooltip("Prompt Presets")
            .on_click(move |_, cx| {
                view_presets_btn.update(cx, |this, cx| {
                    this.prompt_palette.ensure_store_loaded();
                    this.prompt_palette.presets_open = !this.prompt_palette.presets_open;
                    if this.prompt_palette.presets_open {
                        this.prompt_palette.recent_open = false;
                    }
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density);

        let mut presets_pop = Popover::new("prompt-palette-presets-popover")
            .open(presets_open)
            .placement(PopoverPlacement::TopLeft)
            .width(px(320.0))
            .col()
            .trigger(presets_trigger)
            .on_close(move |_, cx| {
                view_presets_close.update(cx, |this, cx| {
                    if this.prompt_palette.presets_open {
                        this.prompt_palette.presets_open = false;
                        cx.notify();
                    }
                });
            })
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .pb(px(4.0))
                    .child(
                        UiText::new("Prompt Presets")
                            .sm()
                            .color(theme.text.secondary)
                            .theme(theme.clone()),
                    )
                    .when(!draft_for_save.is_empty(), |el| {
                        let save_text = draft_for_save.clone();
                        el.child(
                            Button::new("Save current")
                                .id("prompt-palette-preset-save")
                                .icon("plus")
                                .small()
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, cx| {
                                    let prompt = save_text.clone();
                                    view_presets_save.update(cx, |this, cx| {
                                        this.prompt_palette.ensure_store_loaded();
                                        let id = format!(
                                            "p_{}",
                                            std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0)
                                        );
                                        this.prompt_palette.presets.push(PromptPreset {
                                            id,
                                            title: short_preset_title(&prompt),
                                            prompt,
                                        });
                                        this.prompt_palette.save_store();
                                        this.show_toast(
                                            SnackbarKind::Success,
                                            "Saved prompt preset",
                                            cx,
                                        );
                                        cx.notify();
                                    });
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                    }),
            );

        for (idx, preset) in user_presets.into_iter().enumerate() {
            let val = preset.prompt.clone();
            let del_id = preset.id.clone();
            let view_use = view_presets_item.clone();
            let view_del = view_presets_del.clone();
            presets_pop = presets_pop.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("prompt-preset-u-{idx}")))
                            .flex_1()
                            .min_w_0()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(theme.frame.small.radius))
                            .cursor_pointer()
                            .hover(|s| s.bg(to_hsla(theme.field.bg)))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                let next = val.clone();
                                view_use.update(cx, |this, cx| {
                                    this.prompt_palette.presets_open = false;
                                    this.set_prompt_palette_draft(next, window, cx);
                                });
                            })
                            .child(
                                UiText::new(preset.title)
                                    .sm()
                                    .color(theme.text.primary)
                                    .theme(theme.clone()),
                            ),
                    )
                    .child(
                        Button::icon_square("trash")
                            .id(gpui::SharedString::from(format!("prompt-preset-del-{idx}")))
                            .small()
                            .variant(ButtonVariant::Ghost)
                            .tooltip("Delete preset")
                            .on_click(move |_, cx| {
                                let target = del_id.clone();
                                view_del.update(cx, |this, cx| {
                                    this.prompt_palette.presets.retain(|p| p.id != target);
                                    this.prompt_palette.save_store();
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        }

        presets_pop = presets_pop.child(
            div()
                .px(px(6.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .child(
                    UiText::new("Built-in")
                        .sm()
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                ),
        );
        for (idx, (title, prompt_text)) in BUILTIN_PROMPT_PRESETS.iter().enumerate() {
            let val = (*prompt_text).to_string();
            let view_use = view_presets_item.clone();
            presets_pop = presets_pop.child(
                div()
                    .id(gpui::SharedString::from(format!("prompt-preset-b-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(theme.frame.small.radius))
                    .cursor_pointer()
                    .hover(|s| s.bg(to_hsla(theme.field.bg)))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        let next = val.clone();
                        view_use.update(cx, |this, cx| {
                            this.prompt_palette.presets_open = false;
                            this.set_prompt_palette_draft(next, window, cx);
                        });
                    })
                    .child(
                        UiText::new(*title)
                            .sm()
                            .color(theme.text.primary)
                            .theme(theme.clone()),
                    ),
            );
        }

        let pick_btn = Button::icon_square("pointer-plus")
            .id("prompt-palette-pick")
            .small()
            .variant(if picking {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .tooltip("Pick object from canvas (Shift+Click for multiple)")
            .on_click(move |window, cx| {
                view_pick_btn.update(cx, |this, cx| {
                    this.toggle_prompt_palette_pick(window, cx);
                });
            })
            .theme(theme.clone())
            .density(density);

        let copy_prompt_btn = Button::icon_square("clipboard-copy")
            .id("prompt-palette-copy-system-prompt")
            .small()
            .variant(ButtonVariant::Secondary)
            .tooltip("Copy System Prompt + Canvas Context for Web AI")
            .on_click(move |_, cx| {
                view_copy_prompt.update(cx, |this, cx| {
                    this.copy_web_ai_system_prompt(cx);
                });
            })
            .theme(theme.clone())
            .density(density);

        let paste_json_btn = Button::icon_square("clipboard-check")
            .id("prompt-palette-paste-json")
            .small()
            .variant(ButtonVariant::Secondary)
            .tooltip("Paste & Apply JSON from Clipboard")
            .on_click(move |window, cx| {
                view_paste_json.update(cx, |this, cx| {
                    this.paste_and_apply_clipboard_json(window, cx);
                });
            })
            .theme(theme.clone())
            .density(density);

        let left_controls = if is_json_mode {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .child(scope_pill)
                .child(pick_btn)
                .child(copy_prompt_btn)
                .child(paste_json_btn)
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .child(model_pill)
                .child(scope_pill)
                .child(recent_pop)
                .child(presets_pop)
                .child(pick_btn)
        };

        let controls_row = Frame::medium()
            .transparent()
            .row()
            .align_center()
            .justify_between()
            .child(left_controls)
            .child(action_btn);

        shell = shell.child(controls_row);

        let drop_accent = to_hsla(theme.accent);
        let mut stack = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(chrome_layout::CHROME_GAP))
            .rounded(px(theme.frame.large.radius))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            })
            .when(is_json_mode, |el| {
                el.drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style.border_2().border_color(drop_accent)
                })
                .on_drop::<ExternalPaths>(move |paths, window, cx| {
                    view_drop.update(cx, |this, cx| {
                        this.handle_prompt_palette_file_drop(paths, window, cx);
                    });
                })
            });
        if let Some(files_island) =
            self.prompt_palette_returned_files_island(theme, density, palette_w, cx)
        {
            stack = stack.child(files_island);
        }
        if let Some(status) = status_island {
            stack = stack.child(status);
        }
        stack = stack.child(shell);

        let wrapper = div()
            .id("prompt-palette-overlay")
            .absolute()
            .bottom(px(bottom_offset))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    cx.stop_propagation();
                    view_key.update(cx, |this, cx| this.escape_prompt_palette(window, cx));
                } else if ev.keystroke.key.eq_ignore_ascii_case("up")
                    && ev.keystroke.modifiers.control
                {
                    cx.stop_propagation();
                    view_key.update(cx, |this, cx| {
                        let len = this.prompt_palette.history.len();
                        if len == 0 {
                            return;
                        }
                        let next_idx = match this.prompt_palette.history_index {
                            None => len - 1,
                            Some(0) => 0,
                            Some(i) => i - 1,
                        };
                        if let Some(entry) = this.prompt_palette.history.get(next_idx).cloned() {
                            this.prompt_palette.history_index = Some(next_idx);
                            this.set_prompt_palette_draft(entry, window, cx);
                        }
                    });
                }
            })
            .child(stack);

        let _ = Instant::now();
        Some(wrapper.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_pill_colors_randomize_from_theme_without_immediate_repeats() {
        let theme = Theme::duckx_light();
        let palette = theme_attachment_palette(&theme);
        assert!(palette.len() >= 8);

        let mut rng_state = 42_u64;
        let mut last_rgb = None;
        let mut used = Vec::new();
        for _ in 0..8 {
            let (bg, _fg) =
                pick_random_attachment_colors(&theme, &used, &mut last_rgb, &mut rng_state);
            assert!(
                !used.iter().any(|existing| hsla_matches(*existing, bg)),
                "expected unique pill color among first 8 picks"
            );
            used.push(bg);
        }

        // Subsequent picks after exhausting palette still avoid repeating last_rgb
        let prev = last_rgb;
        let (_bg, _fg) =
            pick_random_attachment_colors(&theme, &used, &mut last_rgb, &mut rng_state);
        assert_ne!(last_rgb, prev);

        // Foreground adapts cleanly for light vs dark pill backgrounds
        let dark_fg = pill_fg_for_bg(gpui_duckx::Color::rgb8(255, 224, 130));
        assert!(dark_fg.l < 0.3);
        let light_fg = pill_fg_for_bg(gpui_duckx::Color::rgb8(45, 55, 160));
        assert!(light_fg.l > 0.9);
    }
}
