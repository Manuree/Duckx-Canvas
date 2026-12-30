//! Manual-run runtime for [`NodeKind::Ai`] nodes and interactive state for [`NodeKind::Prompt`].
//!
//! Never runs automatically on document open or upstream edits. Users trigger
//! [`Editor::run_ai_node`] explicitly via the node's Run button (or `duckx-cli ai run`).
//! Attached `PromptAttachment::File` entries are read lazily on the worker thread
//! immediately before the HTTP request.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::{
    AiOutputMode, ApplyPayloads, AssetId, Command, Document, ImageInputSource, NodeParams,
    ObjectId, Payload, PromptAttachment, ReplaceImageBytes, ReplaceImageItem, ReplaceSvgBytes,
    SetAiNodeOutput, SocketKey, Transform2D, Vec2,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
    px,
};
use gpui_duckx::{
    Density, Elevation, Frame, Icon, SnackbarKind, SurfaceKind, Text as UiText, Theme, to_hsla,
};
use serde_json::json;

use super::Editor;
use crate::ai::{
    AiAttachment, AiNodeOutputMode, AiNodeRunResult, PromptAgentOutput, detect_image_mime,
    encode_base64, parse_prompt_agent_response, run_ai_node_request,
};
use crate::picker::{PickerOutcome, picker_outcome};
use crate::project::TextPaint;
use crate::tasks::{TaskId, TaskKind};
use crate::text_edit::TextSession;

struct AiNodeJob {
    task_id: TaskId,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<AiNodeRunResult, String>>,
    status: String,
}

#[derive(Default)]
pub(crate) struct AiNodesRuntimeState {
    jobs: HashMap<ObjectId, AiNodeJob>,
    errors: HashMap<ObjectId, String>,
    pump: bool,
    pub(crate) prompt_inputs: HashMap<ObjectId, Entity<TextSession>>,
    pub(crate) attach_popover: Option<ObjectId>,
    pub(crate) picking_node: Option<ObjectId>,
    pub(crate) pick_hover_id: Option<ObjectId>,
}

impl AiNodesRuntimeState {
    pub(crate) fn is_running(&self, id: ObjectId) -> bool {
        self.jobs.contains_key(&id)
    }

    pub(crate) fn status_for(&self, id: ObjectId) -> Option<&str> {
        self.jobs.get(&id).map(|j| j.status.as_str())
    }

    pub(crate) fn error_for(&self, id: ObjectId) -> Option<&str> {
        self.errors.get(&id).map(String::as_str)
    }

    pub(crate) fn is_picking(&self) -> bool {
        self.picking_node.is_some()
    }

    pub(crate) fn close_popovers(&mut self) {
        self.attach_popover = None;
        self.picking_node = None;
        self.pick_hover_id = None;
    }

    pub(crate) fn any_prompt_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.prompt_inputs
            .values()
            .any(|entity| entity.read(cx).focus_handle.is_focused(window))
    }

    pub(crate) fn reset(&mut self) {
        for (_, job) in self.jobs.drain() {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.errors.clear();
        self.pump = false;
        self.prompt_inputs.clear();
        self.attach_popover = None;
        self.picking_node = None;
        self.pick_hover_id = None;
    }
}

fn to_service_mode(mode: AiOutputMode) -> AiNodeOutputMode {
    match mode {
        AiOutputMode::Auto => AiNodeOutputMode::Auto,
        AiOutputMode::Text => AiNodeOutputMode::Text,
        AiOutputMode::Image => AiNodeOutputMode::Image,
        AiOutputMode::Svg => AiNodeOutputMode::Svg,
        AiOutputMode::Any => AiNodeOutputMode::Any,
    }
}

fn strip_code_fences(s: &str) -> String {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix("```")
        && let Some(nl) = rest.find('\n')
        && let Some(inner) = rest[nl + 1..].strip_suffix("```")
    {
        return inner.trim_end_matches('\n').to_string();
    }
    trimmed.to_string()
}

pub(crate) fn infer_ai_output_mode(
    doc: &Document,
    node_id: ObjectId,
    configured: AiOutputMode,
) -> AiOutputMode {
    if configured != AiOutputMode::Auto {
        return configured;
    }
    let has_path = !doc.connected_path_targets(node_id).is_empty()
        || !doc.connected_svg_targets(node_id).is_empty()
        || doc
            .connections_from(node_id)
            .iter()
            .any(|(_, conn)| conn.from_socket == SocketKey::PATH);
    if has_path {
        return AiOutputMode::Svg;
    }
    let has_image = !doc.connected_image_preview_targets(node_id).is_empty()
        || doc
            .connections_from(node_id)
            .iter()
            .any(|(_, conn)| conn.from_socket == SocketKey::IMAGE);
    if has_image {
        return AiOutputMode::Image;
    }
    let has_text = !doc.connected_text_targets(node_id).is_empty()
        || doc
            .connections_from(node_id)
            .iter()
            .any(|(_, conn)| conn.from_socket == SocketKey::TEXT);
    if has_text {
        return AiOutputMode::Text;
    }
    AiOutputMode::Auto
}

fn collect_object_attachment(
    doc: &Document,
    from_id: ObjectId,
    from_socket: SocketKey,
    visited: &mut HashSet<ObjectId>,
) -> Option<AiAttachment> {
    if !visited.insert(from_id) {
        return None;
    }
    let payload = doc.object_payload(from_id)?;
    let label = doc
        .object(from_id)
        .map(|o| o.name().to_string())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| duckx_core::payload_kind(&payload).to_string());

    match payload {
        Payload::Path(path) => {
            let xml = duckx_render::vector_paths_to_svg(&[(path, Transform2D::IDENTITY)]);
            Some(AiAttachment::Svg { label, xml })
        }
        Payload::Image(img) => {
            let bytes = doc.asset_bytes(img.asset)?;
            let mime = detect_image_mime(&bytes).to_string();
            Some(AiAttachment::Image {
                label,
                bytes: bytes.to_vec(),
                mime,
            })
        }
        Payload::Svg(svg) => {
            let bytes = doc.asset_bytes(svg.asset)?;
            Some(AiAttachment::Svg {
                label,
                xml: String::from_utf8_lossy(&bytes).into_owned(),
            })
        }
        Payload::Text(t) => Some(AiAttachment::Text {
            label,
            content: t.content.to_string(),
        }),
        Payload::Markdown(md) => Some(AiAttachment::Text {
            label,
            content: md.markdown.to_string(),
        }),
        Payload::CodeBlock(code) => Some(AiAttachment::Text {
            label: format!("{label} ({})", code.language),
            content: code.code.to_string(),
        }),
        Payload::CopyFiles(cf) => Some(AiAttachment::Text {
            label,
            content: cf.from_path.to_string(),
        }),
        Payload::Node(node) => match &node.params {
            NodeParams::Prompt { text, .. } => (!text.trim().is_empty()).then_some(
                AiAttachment::Text {
                    label,
                    content: text.clone(),
                },
            ),
            NodeParams::Ai(ai) => {
                if from_socket == SocketKey::IMAGE
                    && let Some(asset) = ai.last_image_asset
                    && let Some(bytes) = doc.asset_bytes(asset)
                {
                    let mime = detect_image_mime(&bytes).to_string();
                    return Some(AiAttachment::Image {
                        label,
                        bytes: bytes.to_vec(),
                        mime,
                    });
                }
                if matches!(from_socket, SocketKey::PATH | SocketKey::SVG)
                    && !ai.last_svg.trim().is_empty()
                {
                    return Some(AiAttachment::Svg {
                        label,
                        xml: ai.last_svg.clone(),
                    });
                }
                let text = if !ai.last_text.is_empty() {
                    ai.last_text.clone()
                } else if !ai.last_any.is_empty() {
                    ai.last_any.clone()
                } else {
                    ai.last_svg.clone()
                };
                (!text.trim().is_empty()).then_some(AiAttachment::Text {
                    label,
                    content: text,
                })
            }
            NodeParams::ImageInput { source } => match ImageInputSource::parse(source) {
                ImageInputSource::Canvas { index, generation } => {
                    let target_id = doc
                        .iter_objects()
                        .find(|(id, _)| id.index() == index && id.generation() == generation)
                        .map(|(id, _)| id)?;
                    collect_object_attachment(doc, target_id, SocketKey::IMAGE, visited)
                }
                ImageInputSource::Path(raw) => {
                    let trimmed = raw.trim();
                    (!trimmed.is_empty()).then(|| AiAttachment::File {
                        path: PathBuf::from(trimmed),
                    })
                }
                ImageInputSource::Empty => None,
            },
            _ => doc
                .eval_lightweight_output(from_id, from_socket)
                .map(|v| AiAttachment::Text {
                    label,
                    content: format!("{v:?}"),
                }),
        },
        other => {
            if let Some(v) = doc.eval_lightweight_output(from_id, from_socket) {
                return Some(AiAttachment::Text {
                    label,
                    content: format!("{v:?}"),
                });
            }
            let kind = duckx_core::payload_kind(&other);
            let bounds_str = doc
                .world_aabb(from_id)
                .map(|b| {
                    format!(
                        " (x={:.0},y={:.0},w={:.0},h={:.0})",
                        b.min.x,
                        b.min.y,
                        b.width(),
                        b.height()
                    )
                })
                .unwrap_or_default();
            let mut content = format!("kind={kind}{bounds_str}");
            let child_summaries: Vec<String> = doc
                .iter_objects()
                .filter(|(_, cobj)| cobj.parent() == Some(from_id))
                .take(20)
                .filter_map(|(cid, cobj)| {
                    let cpay = doc.object_payload_ref(cid)?;
                    let ckind = duckx_core::payload_kind(cpay);
                    Some(match cpay {
                        Payload::Text(t) if !t.content.trim().is_empty() => {
                            format!("{}(\"{}\")", cobj.name(), t.content.trim())
                        }
                        _ => format!("{}({ckind})", cobj.name()),
                    })
                })
                .collect();
            if !child_summaries.is_empty() {
                content.push_str(&format!("\nchildren: {}", child_summaries.join(", ")));
            }
            Some(AiAttachment::Text { label, content })
        }
    }
}

fn collect_prompt_attachments(
    doc: &Document,
    prompt_node_id: ObjectId,
    ai_node_id: ObjectId,
    prompt_atts: &[PromptAttachment],
    visited: &mut HashSet<ObjectId>,
    out: &mut Vec<AiAttachment>,
) {
    for att in prompt_atts {
        match att {
            PromptAttachment::CanvasObject { key } => {
                let Some(target_id) = doc.object_by_key(key.trim()) else {
                    continue;
                };
                if target_id == prompt_node_id || target_id == ai_node_id {
                    continue;
                }
                if let Some(resolved) =
                    collect_object_attachment(doc, target_id, SocketKey::IMAGE, visited)
                {
                    out.push(resolved);
                }
            }
            PromptAttachment::File { path } => {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    out.push(AiAttachment::File {
                        path: PathBuf::from(trimmed),
                    });
                }
            }
        }
    }
}

pub(crate) fn collect_ai_node_inputs(
    doc: &Document,
    node_id: ObjectId,
) -> (String, String, Vec<AiAttachment>) {
    let Some(Payload::Node(node)) = doc.object_payload(node_id) else {
        return (String::new(), String::new(), Vec::new());
    };
    let NodeParams::Ai(ai) = &node.params else {
        return (String::new(), String::new(), Vec::new());
    };

    let mut prompt = String::new();
    let system = ai.system_prompt.clone();
    let mut attachments = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(node_id);

    for (to_socket, from_obj, from_socket) in doc.input_feeds(node_id) {
        if to_socket == SocketKey::PROMPT {
            if let Some(Payload::Node(n)) = doc.object_payload(from_obj)
                && let NodeParams::Prompt {
                    text,
                    attachments: p_atts,
                } = &n.params
            {
                prompt = text.clone();
                collect_prompt_attachments(
                    doc,
                    from_obj,
                    node_id,
                    p_atts,
                    &mut visited,
                    &mut attachments,
                );
            } else if let Some(duckx_core::ScalarValue::Text(t)) =
                doc.eval_lightweight_output(from_obj, from_socket)
            {
                prompt = t;
            } else if let Some(AiAttachment::Text { content, .. }) =
                collect_object_attachment(doc, from_obj, from_socket, &mut visited)
            {
                prompt = content;
            }
            continue;
        }

        if let Some(Payload::Node(n)) = doc.object_payload(from_obj)
            && let NodeParams::Prompt {
                text,
                attachments: p_atts,
            } = &n.params
        {
            if !text.trim().is_empty() {
                let label = doc
                    .object(from_obj)
                    .map(|o| o.name().to_string())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "Prompt".to_string());
                attachments.push(AiAttachment::Text {
                    label,
                    content: text.clone(),
                });
            }
            collect_prompt_attachments(
                doc,
                from_obj,
                node_id,
                p_atts,
                &mut visited,
                &mut attachments,
            );
            continue;
        }

        if let Some(att) = collect_object_attachment(doc, from_obj, from_socket, &mut visited) {
            attachments.push(att);
        }
    }

    // Attach connected output targets so the AI can see and edit what it drives.
    let path_targets = doc.connected_path_targets(node_id);
    let svg_targets = doc.connected_svg_targets(node_id);
    for tid in path_targets.iter().chain(svg_targets.iter()).copied() {
        let name = doc
            .object(tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Target".to_string());
        if let Some(att) = collect_object_attachment(doc, tid, SocketKey::PATH, &mut visited) {
            let labeled = match att {
                AiAttachment::Svg { xml, .. } => AiAttachment::Svg {
                    label: format!("Connected output target \"{name}\" (edit this SVG)"),
                    xml,
                },
                other => other,
            };
            attachments.push(labeled);
        }
    }

    let text_targets = doc.connected_text_targets(node_id);
    for tid in &text_targets {
        let name = doc
            .object(*tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Text".to_string());
        if let Some(att) = collect_object_attachment(doc, *tid, SocketKey::TEXT, &mut visited) {
            let labeled = match att {
                AiAttachment::Text { content, .. } => AiAttachment::Text {
                    label: format!("Connected output target \"{name}\" (edit this text)"),
                    content,
                },
                other => other,
            };
            attachments.push(labeled);
        }
    }

    let image_targets = doc.connected_image_preview_targets(node_id);
    for tid in &image_targets {
        let name = doc
            .object(*tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Image".to_string());
        if let Some(att) = collect_object_attachment(doc, *tid, SocketKey::IMAGE, &mut visited) {
            let labeled = match att {
                AiAttachment::Image { bytes, mime, .. } => AiAttachment::Image {
                    label: format!("Connected output target \"{name}\""),
                    bytes,
                    mime,
                },
                other => other,
            };
            attachments.push(labeled);
        }
    }

    let effective_mode = infer_ai_output_mode(doc, node_id, ai.output_mode);
    let system = if effective_mode == AiOutputMode::Text && !text_targets.is_empty() {
        let guide = "Return ONLY the final updated text content with no explanation, commentary, or surrounding quotes. Preserve everything in the connected target text that the user did not ask to change.";
        if system.trim().is_empty() {
            guide.to_string()
        } else {
            format!("{guide}\n\n{system}")
        }
    } else {
        system
    };

    (prompt, system, attachments)
}

impl Editor {
    pub(crate) fn sync_prompt_node_inputs(&mut self, cx: &mut Context<Self>) {
        let prompt_nodes: Vec<(ObjectId, String)> = {
            let doc = self.session.document();
            doc.iter_objects()
                .filter_map(|(id, _)| match doc.object_payload(id) {
                    Some(Payload::Node(n)) => match n.params {
                        NodeParams::Prompt { text, .. } => Some((id, text)),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        let live: HashSet<ObjectId> = prompt_nodes.iter().map(|(id, _)| *id).collect();
        self.ai_nodes.prompt_inputs.retain(|id, _| live.contains(id));
        if self
            .ai_nodes
            .attach_popover
            .is_some_and(|id| !live.contains(&id))
        {
            self.ai_nodes.attach_popover = None;
        }
        if self
            .ai_nodes
            .picking_node
            .is_some_and(|id| !live.contains(&id))
        {
            self.ai_nodes.picking_node = None;
            self.ai_nodes.pick_hover_id = None;
        }

        let view = cx.entity();
        for (obj_id, text) in prompt_nodes {
            if let Some(entity) = self.ai_nodes.prompt_inputs.get(&obj_id) {
                let needs_sync = entity.read(cx).content() != text.as_str();
                if needs_sync {
                    let len = text.len();
                    let next = text;
                    entity.update(cx, |s, cx| s.set_content(next, len..len, cx));
                }
                continue;
            }
            let v_change = view.clone();
            let v_cancel = view.clone();
            let initial = text;
            let entity = cx.new(|cx| {
                let mut session = TextSession::new(
                    cx,
                    initial,
                    false,
                    move |range, replacement, _window, cx| {
                        let rep = replacement.to_string();
                        v_change.update(cx, |this, cx| {
                            let Some(Payload::Node(node)) =
                                this.session.document().object_payload(obj_id)
                            else {
                                return;
                            };
                            let NodeParams::Prompt {
                                mut text,
                                attachments,
                            } = node.params
                            else {
                                return;
                            };
                            let mut start = range.start.min(text.len());
                            while start > 0 && !text.is_char_boundary(start) {
                                start -= 1;
                            }
                            let mut end = range.end.min(text.len()).max(start);
                            while end < text.len() && !text.is_char_boundary(end) {
                                end += 1;
                            }
                            text.replace_range(start..end, &rep);
                            this.set_node_params(
                                obj_id,
                                NodeParams::Prompt { text, attachments },
                                true,
                                cx,
                            );
                        });
                    },
                    |_window, _cx| {},
                );
                session.fill_parent = true;
                session.single_line = false;
                session.submit_on_enter = false;
                session.element_id = format!("prompt-node-input-{}", obj_id.index()).into();
                session.set_on_cancel(move |window, cx| {
                    v_cancel.update(cx, |this, cx| {
                        this.focus.focus(window, cx);
                    });
                });
                session
            });
            self.ai_nodes.prompt_inputs.insert(obj_id, entity);
        }
    }

    pub(crate) fn configure_prompt_node_input(
        &self,
        obj_id: ObjectId,
        theme: &Theme,
        density: Density,
        zoom: f32,
        content_scale: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (bool, Option<gpui::FocusHandle>) {
        let Some(entity) = self.ai_nodes.prompt_inputs.get(&obj_id) else {
            return (false, None);
        };
        let scale = (zoom * content_scale).max(0.05);
        let scaled = theme.scaled(scale);
        let sizes = scaled.control_sizes(density);
        let mut paint = TextPaint::default();
        paint.color = to_hsla(scaled.text.primary);
        paint.font_size = px(scaled.typography.md);
        paint.line_height = px((scaled.typography.md * 1.45).max(1.0));
        paint.padding_x = px(sizes.inset_x_compact);
        paint.padding_y = px(scaled.frame.medium.padding * 1.5);
        let handle = entity.read(cx).focus_handle.clone();
        let focused = handle.is_focused(window);
        entity.update(cx, |s, _cx| {
            s.appearance = paint;
            s.placeholder = Some("Write prompt…".into());
            s.placeholder_color = Some(to_hsla(scaled.text.muted));
            s.caret_color = Some(to_hsla(scaled.accent));
        });
        (focused, Some(handle))
    }

    pub(crate) fn append_prompt_attachments(
        &mut self,
        obj_id: ObjectId,
        added: Vec<PromptAttachment>,
        cx: &mut Context<Self>,
    ) {
        if added.is_empty() {
            return;
        }
        let Some(Payload::Node(node)) = self.session.document().object_payload(obj_id) else {
            return;
        };
        let NodeParams::Prompt {
            text,
            mut attachments,
        } = node.params
        else {
            return;
        };
        attachments.extend(added);
        let mut next = NodeParams::Prompt { text, attachments };
        next.sanitize();
        self.set_node_params(obj_id, next, false, cx);
    }

    pub(crate) fn remove_prompt_attachment(
        &mut self,
        obj_id: ObjectId,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(node)) = self.session.document().object_payload(obj_id) else {
            return;
        };
        let NodeParams::Prompt {
            text,
            mut attachments,
        } = node.params
        else {
            return;
        };
        if index >= attachments.len() {
            return;
        }
        attachments.remove(index);
        self.set_node_params(
            obj_id,
            NodeParams::Prompt { text, attachments },
            false,
            cx,
        );
    }

    pub(crate) fn browse_prompt_node_files(
        &mut self,
        obj_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_nodes.attach_popover = None;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("Attach files".into()),
                })
            }) else {
                return;
            };
            let paths = match picker_outcome(rx.await) {
                PickerOutcome::Picked(paths) => paths,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let added: Vec<PromptAttachment> = paths
                .into_iter()
                .map(|p| PromptAttachment::File {
                    path: p.to_string_lossy().into_owned(),
                })
                .collect();
            if added.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.append_prompt_attachments(obj_id, added, cx);
            });
        })
        .detach();
    }

    pub(crate) fn start_prompt_node_pick(
        &mut self,
        obj_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_transient_popovers();
        self.ai_nodes.picking_node = Some(obj_id);
        self.ai_nodes.pick_hover_id = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn cancel_prompt_node_pick(&mut self, cx: &mut Context<Self>) {
        if self.ai_nodes.picking_node.take().is_some()
            || self.ai_nodes.pick_hover_id.take().is_some()
        {
            self.ai_nodes.pick_hover_id = None;
            cx.notify();
        }
    }

    fn resolve_prompt_pick_target(
        &self,
        hit_key: Option<&str>,
        world: Vec2,
    ) -> Option<ObjectId> {
        let prompt_id = self.ai_nodes.picking_node?;
        let doc = self.session.document();
        let id = hit_key
            .and_then(|k| doc.object_by_key(k))
            .or_else(|| doc.hit_test_in_scope(world, self.session.isolated_group()))?;
        (id != prompt_id).then_some(id)
    }

    pub(crate) fn update_prompt_node_pick_hover(
        &mut self,
        hit_key: Option<&str>,
        world: Vec2,
        cx: &mut Context<Self>,
    ) {
        let next = self.resolve_prompt_pick_target(hit_key, world);
        if self.ai_nodes.pick_hover_id != next {
            self.ai_nodes.pick_hover_id = next;
            cx.notify();
        }
    }

    pub(crate) fn complete_prompt_node_pick(
        &mut self,
        hit_key: Option<&str>,
        screen: Vec2,
        keep_picking: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt_id) = self.ai_nodes.picking_node else {
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let Some(target_id) = self.resolve_prompt_pick_target(hit_key, world) else {
            if !keep_picking {
                self.cancel_prompt_node_pick(cx);
            }
            return;
        };
        let Some(key) = self
            .session
            .document()
            .object(target_id)
            .map(|o| o.key().to_string())
        else {
            return;
        };
        self.append_prompt_attachments(prompt_id, vec![PromptAttachment::CanvasObject { key }], cx);
        if !keep_picking {
            self.ai_nodes.picking_node = None;
            self.ai_nodes.pick_hover_id = None;
        }
        cx.notify();
    }

    pub(super) fn prompt_node_pick_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.ai_nodes.is_picking() {
            return None;
        }
        let mut layer = div().absolute().inset_0().overflow_hidden();
        if let Some(id) = self.ai_nodes.pick_hover_id
            && let Some(aabb) = self.session.document().world_aabb(id)
        {
            let doc = self.session.document();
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
            let text_fg = gpui::hsla(0.0, 0.0, 1.0, 1.0);
            let mut box_el = div()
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
                box_el = box_el.child(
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
            layer = layer.child(box_el);
        }

        let view_cancel = cx.entity();
        let hint = div()
            .absolute()
            .top(px(14.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                Frame::medium()
                    .surface(SurfaceKind::Floating)
                    .elevation(Elevation::Floating)
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .child(
                                Icon::new("pointer-plus")
                                    .size(px(14.0))
                                    .color(theme.accent)
                                    .theme(theme.clone()),
                            )
                            .child(
                                UiText::new(
                                    "Click an object to attach (Shift+Click for multiple · Esc to cancel)",
                                )
                                .sm()
                                .color(theme.text.primary)
                                .theme(theme.clone()),
                            )
                            .child(
                                gpui_duckx::Button::icon_square("x")
                                    .id("prompt-node-pick-cancel")
                                    .compact()
                                    .ghost()
                                    .tooltip("Cancel pick")
                                    .on_click(move |_, cx| {
                                        view_cancel.update(cx, |this, cx| {
                                            this.cancel_prompt_node_pick(cx);
                                        });
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    ),
            );
        Some(layer.child(hint).into_any_element())
    }

    pub(crate) fn run_ai_node(&mut self, obj_id: ObjectId, cx: &mut Context<Self>) {
        if self.ai_nodes.is_running(obj_id) {
            return;
        }
        let Some(Payload::Node(node)) = self.session.document().object_payload(obj_id) else {
            return;
        };
        let NodeParams::Ai(ai) = node.params else {
            return;
        };

        let (prompt, system_prompt, attachments) =
            collect_ai_node_inputs(self.session.document(), obj_id);
        if prompt.trim().is_empty() && attachments.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "Connect a Prompt node or input before running",
                cx,
            );
            return;
        }
        let effective_mode =
            infer_ai_output_mode(self.session.document(), obj_id, ai.output_mode);
        let mut cfg = self.ai.config.clone();
        if !ai.provider_id.trim().is_empty() {
            cfg.select_by_id(ai.provider_id.trim());
        }
        let model_override = (!ai.model.trim().is_empty()).then_some(ai.model.clone());
        let mode = to_service_mode(effective_mode);
        let title = self
            .session
            .document()
            .object(obj_id)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "AI Node".to_string());

        let (task_id, cancel_flag) = self.tasks.start(
            TaskKind::AiRequest,
            title,
            Some(effective_mode.label().to_string()),
            None,
            true,
        );
        let cancel_worker = cancel_flag.clone();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let res = run_ai_node_request(
                &cfg,
                model_override.as_deref(),
                (!system_prompt.trim().is_empty()).then_some(system_prompt.as_str()),
                &prompt,
                mode,
                &attachments,
                Some(&cancel_worker),
            );
            let _ = tx.send(res);
        });

        self.ai_nodes.errors.remove(&obj_id);
        self.ai_nodes.jobs.insert(
            obj_id,
            AiNodeJob {
                task_id,
                cancel_flag,
                receiver: rx,
                status: format!("Running ({})…", effective_mode.label()),
            },
        );
        self.ensure_ai_nodes_pump(cx);
        cx.notify();
    }

    pub(crate) fn cancel_ai_node(&mut self, obj_id: ObjectId, cx: &mut Context<Self>) {
        if let Some(job) = self.ai_nodes.jobs.remove(&obj_id) {
            job.cancel_flag.store(true, Ordering::Relaxed);
            self.tasks.mark_cancelled(job.task_id, None);
        }
        cx.notify();
    }

    fn ensure_ai_nodes_pump(&mut self, cx: &mut Context<Self>) {
        if self.ai_nodes.pump {
            return;
        }
        self.ai_nodes.pump = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| this.poll_ai_nodes(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_ai_nodes(&mut self, cx: &mut Context<Self>) -> bool {
        let mut finished: Vec<(ObjectId, Result<AiNodeRunResult, String>)> = Vec::new();
        let mut cancelled: Vec<ObjectId> = Vec::new();

        for (&id, job) in &self.ai_nodes.jobs {
            if job.cancel_flag.load(Ordering::Relaxed) {
                cancelled.push(id);
                continue;
            }
            match job.receiver.try_recv() {
                Ok(res) => finished.push((id, res)),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    finished.push((id, Err("AI worker exited unexpectedly".to_string())));
                }
            }
        }

        for id in cancelled {
            self.cancel_ai_node(id, cx);
        }

        let any_finished = !finished.is_empty();
        for (id, res) in finished {
            let Some(job) = self.ai_nodes.jobs.remove(&id) else {
                continue;
            };
            match res {
                Ok(out) => {
                    self.apply_ai_node_output(id, out);
                    self.ai_nodes.errors.remove(&id);
                    self.tasks.complete(job.task_id, Some("Done".to_string()));
                }
                Err(err) => {
                    if err == "Cancelled" {
                        self.tasks.mark_cancelled(job.task_id, None);
                    } else {
                        self.tasks.fail(job.task_id, err.clone());
                        self.ai_nodes.errors.insert(id, err.clone());
                        self.show_toast(SnackbarKind::Error, format!("AI Node: {err}"), cx);
                    }
                }
            }
        }

        if any_finished {
            cx.notify();
        }
        if self.ai_nodes.jobs.is_empty() {
            self.ai_nodes.pump = false;
            false
        } else {
            true
        }
    }

    fn apply_ai_node_output(&mut self, id: ObjectId, out: AiNodeRunResult) {
        let started_tx = self
            .session
            .begin_transaction(Some("AI Node Run".to_string()));

        let _ = self.session.exec(SetAiNodeOutput {
            id,
            text: out.text.clone(),
            svg: out.svg_xml.clone(),
            any: out.any_json.clone(),
            image_bytes: out.image_bytes.clone(),
        });

        let mut payload_updates: Vec<(ObjectId, Payload)> = Vec::new();
        let path_targets = self.session.document().connected_path_targets(id);
        let svg_targets = self.session.document().connected_svg_targets(id);
        let text_targets = self.session.document().connected_text_targets(id);
        let image_targets = self.session.document().connected_image_preview_targets(id);

        if let Some(ref svg) = out.svg_xml
            && !svg.trim().is_empty()
            && !path_targets.is_empty()
            && let Ok(path) = duckx_render::svg_to_compound_vector_path(svg.as_bytes())
        {
            for target_id in &path_targets {
                payload_updates.push((*target_id, Payload::Path(path.clone())));
            }
        }

        if let Some(ref raw_text) = out.text
            && !raw_text.is_empty()
            && !text_targets.is_empty()
        {
            let doc = self.session.document();
            for target_id in &text_targets {
                match doc.object_payload(*target_id) {
                    Some(Payload::Text(mut t)) => {
                        t.set_content(raw_text.trim_end_matches('\r'));
                        payload_updates.push((*target_id, Payload::Text(t)));
                    }
                    Some(Payload::Markdown(mut m)) => {
                        m.markdown = Arc::from(raw_text.as_str());
                        payload_updates.push((*target_id, Payload::Markdown(m)));
                    }
                    Some(Payload::CodeBlock(mut c)) => {
                        c.code = Arc::from(strip_code_fences(raw_text));
                        payload_updates.push((*target_id, Payload::CodeBlock(c)));
                    }
                    Some(Payload::Bookmark(mut b)) => {
                        b.label = Arc::from(raw_text.trim());
                        payload_updates.push((*target_id, Payload::Bookmark(b)));
                    }
                    _ => {}
                }
            }
        }

        if !payload_updates.is_empty() {
            let _ = self.session.exec(ApplyPayloads {
                updates: payload_updates,
                transforms: Vec::new(),
                coalesce: false,
            });
        }

        if let Some(ref svg) = out.svg_xml
            && !svg.trim().is_empty()
            && !svg_targets.is_empty()
        {
            let bytes = svg.as_bytes().to_vec();
            let (w, h) = duckx_render::svg_intrinsic_size(&bytes).unwrap_or((240.0, 240.0));
            for target_id in &svg_targets {
                let _ = self.session.exec(ReplaceSvgBytes {
                    id: *target_id,
                    bytes: bytes.clone(),
                    width: w,
                    height: h,
                });
            }
        }

        if let Some(ref img_bytes) = out.image_bytes
            && !img_bytes.is_empty()
            && !image_targets.is_empty()
        {
            let items: Vec<ReplaceImageItem> = image_targets
                .into_iter()
                .map(|target_id| ReplaceImageItem::from((target_id, img_bytes.clone())))
                .collect();
            let _ = self.session.exec(ReplaceImageBytes { items });
        }

        if started_tx {
            let _ = self.session.commit_transaction();
        }
    }

    pub(crate) fn place_ai_node_output_on_canvas(
        &mut self,
        obj_id: ObjectId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.session.document();
        let Some(Payload::Node(node)) = doc.object_payload(obj_id) else {
            return;
        };
        let NodeParams::Ai(ai) = node.params else {
            return;
        };
        let origin = doc
            .world_aabb(obj_id)
            .map(|b| (b.max.x + 32.0, b.min.y))
            .unwrap_or((100.0, 100.0));

        let commands_res: Result<Vec<Command>, String> = if !ai.last_any.trim().is_empty()
            && let PromptAgentOutput::Commands { commands, .. } =
                parse_prompt_agent_response(&ai.last_any)
        {
            serde_json::from_value(serde_json::Value::Array(commands)).map_err(|e| e.to_string())
        } else if let Some(asset_id) = ai.last_image_asset
            && let Some(bytes) = doc.asset_bytes(asset_id)
        {
            let encoded = encode_base64(&bytes);
            serde_json::from_value(json!([{
                "cmd": "add_image",
                "name": "AI Image",
                "bytes_base64": encoded,
                "x": origin.0,
                "y": origin.1
            }]))
            .map_err(|e| e.to_string())
        } else if !ai.last_svg.trim().is_empty() {
            let encoded = encode_base64(ai.last_svg.as_bytes());
            serde_json::from_value(json!([{
                "cmd": "add_svg",
                "name": "AI SVG",
                "bytes_base64": encoded,
                "x": origin.0,
                "y": origin.1,
                "width": 240.0,
                "height": 240.0
            }]))
            .map_err(|e| e.to_string())
        } else if !ai.last_text.trim().is_empty() {
            serde_json::from_value(json!([{
                "cmd": "add_text",
                "name": "AI Text",
                "text": ai.last_text,
                "x": origin.0,
                "y": origin.1,
                "width": 320.0
            }]))
            .map_err(|e| e.to_string())
        } else {
            return;
        };

        let commands = match commands_res {
            Ok(cmds) => cmds,
            Err(err) => {
                self.show_toast(SnackbarKind::Error, format!("Place failed: {err}"), cx);
                return;
            }
        };

        if let Err((_code, err)) = self.exec_live_commands(
            commands,
            true,
            Some("AI Node Output".to_string()),
            Some("AI".to_string()),
            None,
            false,
            false,
            cx,
        ) {
            self.show_toast(SnackbarKind::Error, format!("Place failed: {err}"), cx);
        }
    }

    pub(crate) fn ai_node_has_output(ai: &duckx_core::AiNodeParams) -> bool {
        ai.last_image_asset.is_some()
            || !ai.last_svg.trim().is_empty()
            || !ai.last_text.trim().is_empty()
            || !ai.last_any.trim().is_empty()
    }

    #[allow(dead_code)]
    pub(crate) fn ai_node_image_asset(&self, id: ObjectId) -> Option<AssetId> {
        match self.session.document().object_payload(id)? {
            Payload::Node(n) => match n.params {
                NodeParams::Ai(ai) => ai.last_image_asset,
                _ => None,
            },
            _ => None,
        }
    }
}
