//! `duckx-cli ai run` — headless execution of [`NodeKind::Ai`] nodes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use duckx_core::{
    AiOutputMode, ApplyPayloads, Document, FsPolicy, ImageInputSource, NodeParams, ObjectId,
    Payload, PromptAttachment, ReplaceImageBytes, ReplaceImageItem, ReplaceSvgBytes, SaveOptions,
    Session, SetAiNodeOutput, SocketKey, Vec2, save_duckx_to_path,
};
use duckx_services::ai::{
    AiAttachment, AiConfig, AiNodeOutputMode, AiNodeRunResult, detect_image_mime,
    run_ai_node_request,
};
use serde_json::json;

use crate::{CliError, backup_existing_file_best_effort, load_package_for_mutation};

fn resolve_node(doc: &Document, selector: &str) -> Result<ObjectId, CliError> {
    if let Some(id) = doc.object_by_key(selector) {
        return Ok(id);
    }
    let mut matches = Vec::new();
    for (id, obj) in doc.iter_objects() {
        if obj.name().eq_ignore_ascii_case(selector)
            && matches!(doc.object_payload(id), Some(Payload::Node(n)) if matches!(n.params, NodeParams::Ai(_)))
        {
            matches.push(id);
        }
    }
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(CliError::not_found(format!(
            "AI node `{selector}` not found"
        ))),
        _ => Err(CliError::usage(format!(
            "Ambiguous AI node name `{selector}`; pass the object key instead"
        ))),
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

fn infer_output_mode(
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
    from_obj: ObjectId,
    from_socket: SocketKey,
    policy: &FsPolicy,
) -> Result<Option<AiAttachment>, CliError> {
    let Some(payload) = doc.object_payload(from_obj) else {
        return Ok(None);
    };
    let label = doc
        .object(from_obj)
        .map(|o| o.name().to_string())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| duckx_core::payload_kind(&payload).to_string());

    let att = match payload {
        #[cfg(feature = "render")]
        Payload::Path(path) => {
            let xml = duckx_render::vector_paths_to_svg(&[(path, duckx_core::Transform2D::IDENTITY)]);
            Some(AiAttachment::Svg { label, xml })
        }
        Payload::Image(img) => doc.asset_bytes(img.asset).map(|bytes| {
            let mime = detect_image_mime(&bytes).to_string();
            AiAttachment::Image {
                label,
                bytes: bytes.to_vec(),
                mime,
            }
        }),
        Payload::Svg(svg) => doc.asset_bytes(svg.asset).map(|bytes| AiAttachment::Svg {
            label,
            xml: String::from_utf8_lossy(&bytes).into_owned(),
        }),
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
        Payload::Bookmark(bm) => Some(AiAttachment::Text {
            label,
            content: bm.label.to_string(),
        }),
        Payload::CopyFiles(cf) => Some(AiAttachment::Text {
            label,
            content: cf.from_path.to_string(),
        }),
        Payload::Node(n) => match &n.params {
            NodeParams::Prompt { text, .. } => (!text.trim().is_empty()).then_some(
                AiAttachment::Text {
                    label,
                    content: text.clone(),
                },
            ),
            NodeParams::Ai(src_ai) => {
                if from_socket == SocketKey::IMAGE
                    && let Some(asset) = src_ai.last_image_asset
                    && let Some(bytes) = doc.asset_bytes(asset)
                {
                    let mime = detect_image_mime(&bytes).to_string();
                    Some(AiAttachment::Image {
                        label,
                        bytes: bytes.to_vec(),
                        mime,
                    })
                } else if matches!(from_socket, SocketKey::PATH | SocketKey::SVG)
                    && !src_ai.last_svg.trim().is_empty()
                {
                    Some(AiAttachment::Svg {
                        label,
                        xml: src_ai.last_svg.clone(),
                    })
                } else if !src_ai.last_text.trim().is_empty() {
                    Some(AiAttachment::Text {
                        label,
                        content: src_ai.last_text.clone(),
                    })
                } else {
                    None
                }
            }
            NodeParams::ImageInput { source } => match ImageInputSource::parse(source) {
                ImageInputSource::Canvas { index, generation } => {
                    if let Some((target_id, _)) = doc
                        .iter_objects()
                        .find(|(id, _)| id.index() == index && id.generation() == generation)
                        && target_id != from_obj
                    {
                        return collect_object_attachment(
                            doc,
                            target_id,
                            SocketKey::IMAGE,
                            policy,
                        );
                    }
                    None
                }
                ImageInputSource::Path(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        let p = PathBuf::from(trimmed);
                        policy.check_read(&p).map_err(|e| {
                            CliError::sandbox(format!("ImageInput attachment denied: {e}"))
                        })?;
                        Some(AiAttachment::File { path: p })
                    }
                }
                ImageInputSource::Empty => None,
            },
            _ => doc
                .eval_lightweight_output(from_obj, from_socket)
                .map(|v| AiAttachment::Text {
                    label,
                    content: format!("{v:?}"),
                }),
        },
        other => {
            if let Some(v) = doc.eval_lightweight_output(from_obj, from_socket) {
                Some(AiAttachment::Text {
                    label,
                    content: format!("{v:?}"),
                })
            } else {
                let kind = duckx_core::payload_kind(&other);
                let bounds_str = doc
                    .world_aabb(from_obj)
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
                    .filter(|(_, cobj)| cobj.parent() == Some(from_obj))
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
    };
    Ok(att)
}

fn collect_prompt_attachments(
    doc: &Document,
    prompt_node_id: ObjectId,
    ai_node_id: ObjectId,
    prompt_atts: &[PromptAttachment],
    policy: &FsPolicy,
    out: &mut Vec<AiAttachment>,
) -> Result<(), CliError> {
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
                    collect_object_attachment(doc, target_id, SocketKey::IMAGE, policy)?
                {
                    out.push(resolved);
                }
            }
            PromptAttachment::File { path } => {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let p = PathBuf::from(trimmed);
                policy
                    .check_read(&p)
                    .map_err(|e| CliError::sandbox(format!("Prompt file attachment denied: {e}")))?;
                out.push(AiAttachment::File { path: p });
            }
        }
    }
    Ok(())
}

fn collect_inputs(
    doc: &Document,
    node_id: ObjectId,
    policy: &FsPolicy,
) -> Result<(String, String, Vec<AiAttachment>), CliError> {
    let Some(Payload::Node(node)) = doc.object_payload(node_id) else {
        return Err(CliError::exec("Target object is not a node"));
    };
    let NodeParams::Ai(ai) = &node.params else {
        return Err(CliError::exec("Target node is not an AI node"));
    };

    let mut prompt = String::new();
    let system = ai.system_prompt.clone();
    let mut attachments = Vec::new();
    let mut seen_targets = HashSet::new();
    seen_targets.insert(node_id);

    for (to_socket, from_obj, from_socket) in doc.input_feeds(node_id) {
        seen_targets.insert(from_obj);
        if to_socket == SocketKey::PROMPT {
            if let Some(Payload::Node(n)) = doc.object_payload(from_obj)
                && let NodeParams::Prompt {
                    text,
                    attachments: p_atts,
                } = &n.params
            {
                prompt = text.clone();
                for att in p_atts {
                    if let PromptAttachment::CanvasObject { key } = att
                        && let Some(tid) = doc.object_by_key(key.trim())
                    {
                        seen_targets.insert(tid);
                    }
                }
                collect_prompt_attachments(
                    doc,
                    from_obj,
                    node_id,
                    p_atts,
                    policy,
                    &mut attachments,
                )?;
            } else if let Some(duckx_core::ScalarValue::Text(t)) =
                doc.eval_lightweight_output(from_obj, from_socket)
            {
                prompt = t;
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
            for att in p_atts {
                if let PromptAttachment::CanvasObject { key } = att
                    && let Some(tid) = doc.object_by_key(key.trim())
                {
                    seen_targets.insert(tid);
                }
            }
            collect_prompt_attachments(doc, from_obj, node_id, p_atts, policy, &mut attachments)?;
            continue;
        }

        if let Some(att) = collect_object_attachment(doc, from_obj, from_socket, policy)? {
            attachments.push(att);
        }
    }

    // Attach connected output targets so the AI knows what it is editing.
    let path_targets = doc.connected_path_targets(node_id);
    let svg_targets = doc.connected_svg_targets(node_id);
    for tid in path_targets.iter().chain(svg_targets.iter()).copied() {
        if !seen_targets.insert(tid) {
            continue;
        }
        let name = doc
            .object(tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Target".to_string());
        if let Some(att) = collect_object_attachment(doc, tid, SocketKey::PATH, policy)? {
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
        if !seen_targets.insert(*tid) {
            continue;
        }
        let name = doc
            .object(*tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Text".to_string());
        if let Some(att) = collect_object_attachment(doc, *tid, SocketKey::TEXT, policy)? {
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
        if !seen_targets.insert(*tid) {
            continue;
        }
        let name = doc
            .object(*tid)
            .map(|o| o.name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Image".to_string());
        if let Some(att) = collect_object_attachment(doc, *tid, SocketKey::IMAGE, policy)? {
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

    let effective_mode = infer_output_mode(doc, node_id, ai.output_mode);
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

    Ok((prompt, system, attachments))
}

fn apply_ai_outputs(session: &mut Session, id: ObjectId, res: &AiNodeRunResult) {
    let started_tx = session.begin_transaction(Some("AI Node Run".to_string()));
    let _ = session.exec(SetAiNodeOutput {
        id,
        text: res.text.clone(),
        svg: res.svg_xml.clone(),
        any: res.any_json.clone(),
        image_bytes: res.image_bytes.clone(),
    });

    let mut payload_updates: Vec<(ObjectId, Payload)> = Vec::new();
    #[cfg(feature = "render")]
    let path_targets = session.document().connected_path_targets(id);
    let svg_targets = session.document().connected_svg_targets(id);
    let text_targets = session.document().connected_text_targets(id);
    let image_targets = session.document().connected_image_preview_targets(id);

    #[cfg(feature = "render")]
    if let Some(ref svg) = res.svg_xml
        && !svg.trim().is_empty()
        && !path_targets.is_empty()
        && let Ok(path) = duckx_render::svg_to_compound_vector_path(svg.as_bytes())
    {
        for target_id in &path_targets {
            payload_updates.push((*target_id, Payload::Path(path.clone())));
        }
    }

    if let Some(ref raw_text) = res.text
        && !raw_text.is_empty()
        && !text_targets.is_empty()
    {
        let doc = session.document();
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
        let _ = session.exec(ApplyPayloads {
            updates: payload_updates,
            transforms: Vec::new(),
            coalesce: false,
        });
    }

    if let Some(ref svg) = res.svg_xml
        && !svg.trim().is_empty()
        && !svg_targets.is_empty()
    {
        let bytes = svg.as_bytes().to_vec();
        #[cfg(feature = "render")]
        let (w, h) = duckx_render::svg_intrinsic_size(&bytes).unwrap_or((240.0, 240.0));
        #[cfg(not(feature = "render"))]
        let (w, h) = (240.0, 240.0);
        for target_id in &svg_targets {
            let _ = session.exec(ReplaceSvgBytes {
                id: *target_id,
                bytes: bytes.clone(),
                width: w,
                height: h,
            });
        }
    }

    if let Some(ref img_bytes) = res.image_bytes
        && !img_bytes.is_empty()
        && !image_targets.is_empty()
    {
        let items: Vec<ReplaceImageItem> = image_targets
            .into_iter()
            .map(|target_id| ReplaceImageItem::from((target_id, img_bytes.clone())))
            .collect();
        let _ = session.exec(ReplaceImageBytes { items });
    }

    if started_tx {
        let _ = session.commit_transaction();
    }
}

pub(crate) fn cmd_ai(args: &[String]) -> Result<String, CliError> {
    if args.is_empty() || args[0] != "run" {
        return Err(CliError::usage(
            "Usage: duckx-cli ai run <file.duckx> --node <key-or-name> [--provider <id>] [--model <id>] [--out <out.duckx>] [--out-files-dir <dir>] [--no-fs | --allow-dir <dir>] [--allow-recovery] [--json]",
        ));
    }

    let mut file_path: Option<PathBuf> = None;
    let mut node_sel: Option<String> = None;
    let mut provider_override: Option<String> = None;
    let mut model_override: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut out_files_dir: Option<PathBuf> = None;
    let mut allow_dir: Option<PathBuf> = None;
    let mut no_fs = false;
    let mut allow_recovery = false;
    let mut as_json = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--node" => {
                i += 1;
                node_sel = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--node requires a value"))?
                        .clone(),
                );
            }
            "--provider" => {
                i += 1;
                provider_override = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--provider requires a value"))?
                        .clone(),
                );
            }
            "--model" => {
                i += 1;
                model_override = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--model requires a value"))?
                        .clone(),
                );
            }
            "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--out requires a path"))?,
                ));
            }
            "--out-files-dir" => {
                i += 1;
                out_files_dir = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--out-files-dir requires a directory"))?,
                ));
            }
            "--allow-dir" => {
                i += 1;
                allow_dir = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--allow-dir requires a directory"))?,
                ));
            }
            "--no-fs" => no_fs = true,
            "--allow-recovery" => allow_recovery = true,
            "--json" => as_json = true,
            flag if flag.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{flag}` for `ai run`"
                )));
            }
            pos if file_path.is_none() => file_path = Some(PathBuf::from(pos)),
            extra => {
                return Err(CliError::usage(format!(
                    "Unexpected argument `{extra}` for `ai run`"
                )));
            }
        }
        i += 1;
    }

    let path = file_path.ok_or_else(|| CliError::usage("`ai run` requires <file.duckx>"))?;
    let node_sel =
        node_sel.ok_or_else(|| CliError::usage("`ai run` requires --node <key|name>"))?;

    let policy = if no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = allow_dir {
        FsPolicy::AllowDir(dir)
    } else {
        FsPolicy::Unrestricted
    };

    let loaded = load_package_for_mutation(&path, allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);

    let node_id = resolve_node(session.document(), &node_sel)?;
    let Some(Payload::Node(node)) = session.document().object_payload(node_id) else {
        return Err(CliError::exec("Target is not a node"));
    };
    let NodeParams::Ai(ai) = node.params else {
        return Err(CliError::exec("Target is not an AI node"));
    };

    let (prompt, system_prompt, attachments) =
        collect_inputs(session.document(), node_id, &policy)?;
    let mut cfg = AiConfig::load();
    let provider_id = provider_override
        .as_deref()
        .or_else(|| (!ai.provider_id.trim().is_empty()).then_some(ai.provider_id.as_str()));
    if let Some(pid) = provider_id {
        cfg.select_by_id(pid);
    }
    let effective_model = model_override
        .as_deref()
        .or_else(|| (!ai.model.trim().is_empty()).then_some(ai.model.as_str()));

    let effective_mode = infer_output_mode(session.document(), node_id, ai.output_mode);
    let res = run_ai_node_request(
        &cfg,
        effective_model,
        (!system_prompt.trim().is_empty()).then_some(system_prompt.as_str()),
        &prompt,
        to_service_mode(effective_mode),
        &attachments,
        None,
    )
    .map_err(CliError::exec)?;

    apply_ai_outputs(&mut session, node_id, &res);

    let mut file_entries = Vec::with_capacity(res.files.len());
    if let Some(ref dir) = out_files_dir
        && !res.files.is_empty()
    {
        policy
            .check_write(dir)
            .map_err(|e| CliError::sandbox(format!("--out-files-dir denied: {e}")))?;
        std::fs::create_dir_all(dir)
            .map_err(|e| CliError::io(format!("Cannot create {}: {e}", dir.display())))?;
    }
    for (idx, file) in res.files.iter().enumerate() {
        let name = file.display_name(idx);
        let safe_name = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&name)
            .trim()
            .to_string();
        let saved_path = if let Some(ref dir) = out_files_dir {
            let dest = dir.join(&safe_name);
            policy
                .check_write(&dest)
                .map_err(|e| CliError::sandbox(format!("Returned file write denied: {e}")))?;
            std::fs::write(&dest, &file.bytes)
                .map_err(|e| CliError::io(format!("Cannot write {}: {e}", dest.display())))?;
            Some(dest.display().to_string())
        } else {
            None
        };
        file_entries.push(json!({
            "name": safe_name,
            "mime_type": file.mime_type,
            "bytes": file.bytes.len(),
            "saved_path": saved_path,
        }));
    }

    let save_target = out_path.as_ref().unwrap_or(&path);
    if out_path.is_none() {
        backup_existing_file_best_effort(&path);
    }
    save_duckx_to_path(save_target, session.document(), SaveOptions::default())
        .map_err(|e| CliError::io(format!("Cannot save {}: {e}", save_target.display())))?;

    if as_json {
        Ok(serde_json::to_string_pretty(&json!({
            "ok": true,
            "node": node_sel,
            "output_path": save_target.display().to_string(),
            "has_text": res.text.is_some(),
            "has_svg": res.svg_xml.is_some(),
            "has_image": res.image_bytes.is_some(),
            "has_any": res.any_json.is_some(),
            "file_count": res.files.len(),
            "files": file_entries,
            "usage": res.usage,
            "text": res.text,
        }))
        .unwrap())
    } else {
        Ok(res.text.unwrap_or_else(|| "AI node completed.".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{NodePayload, Transform2D};

    #[test]
    fn collect_inputs_reads_prompt_node_attachments_and_enforces_fs_policy() {
        let tmp = std::env::temp_dir().join(format!("duckx_ai_cmd_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let ref_file = tmp.join("spec.md");
        std::fs::write(&ref_file, "# Spec").unwrap();

        let mut doc = Document::new();
        let text_id = doc
            .add_text(
                "Notes",
                duckx_core::Text::new("Hello canvas"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let text_key = doc.object(text_id).unwrap().key().to_string();

        // 1x1 transparent PNG
        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let img_id = doc
            .add_image("RefImg", 20.0, 20.0, &png_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let img_key = doc.object(img_id).unwrap().key().to_string();

        let prompt_id = doc
            .add_node(
                "MainPrompt",
                NodePayload::from_params(
                    NodeParams::Prompt {
                        text: "Summarize both".to_string(),
                        attachments: vec![
                            PromptAttachment::CanvasObject { key: text_key },
                            PromptAttachment::CanvasObject { key: img_key },
                            PromptAttachment::File {
                                path: ref_file.to_string_lossy().to_string(),
                            },
                        ],
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ai_id = doc
            .add_node(
                "Worker",
                NodePayload::from_params(NodeParams::Ai(Default::default()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(prompt_id, SocketKey::TEXT, ai_id, SocketKey::PROMPT)
            .unwrap();

        // FsPolicy::Disabled must reject file attachments with sandbox exit code 4.
        let err = collect_inputs(&doc, ai_id, &FsPolicy::Disabled).unwrap_err();
        assert_eq!(err.exit_code(), 4);

        // AllowDir allows reading the file and collects all attachments.
        let (prompt, _sys, atts) =
            collect_inputs(&doc, ai_id, &FsPolicy::AllowDir(tmp.clone())).unwrap();
        assert_eq!(prompt, "Summarize both");
        assert_eq!(atts.len(), 3);
        assert!(matches!(&atts[0], AiAttachment::Text { content, .. } if content == "Hello canvas"));
        assert!(matches!(&atts[1], AiAttachment::Image { .. }));
        assert!(matches!(&atts[2], AiAttachment::File { path } if path == &ref_file));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn infer_output_mode_and_attach_connected_text_and_path_targets() {
        let mut doc = Document::new();
        let prompt_id = doc
            .add_node(
                "Prompt",
                NodePayload::from_params(
                    NodeParams::Prompt {
                        text: "Replace wrong with wong".to_string(),
                        attachments: Vec::new(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ai_text = doc
            .add_node(
                "AiText",
                NodePayload::from_params(NodeParams::Ai(Default::default()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let text_target = doc
            .add_text(
                "Headline",
                duckx_core::Text::new("This is wrong"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(prompt_id, SocketKey::TEXT, ai_text, SocketKey::PROMPT)
            .unwrap();
        doc.connect(ai_text, SocketKey::TEXT, text_target, SocketKey::TEXT)
            .unwrap();

        assert_eq!(
            infer_output_mode(&doc, ai_text, AiOutputMode::Auto),
            AiOutputMode::Text
        );
        let (prompt, sys, atts) = collect_inputs(&doc, ai_text, &FsPolicy::Disabled).unwrap();
        assert_eq!(prompt, "Replace wrong with wong");
        assert!(sys.contains("Return ONLY the final updated text content"));
        assert!(matches!(
            atts.as_slice(),
            [AiAttachment::Text { label, content }]
                if label.contains("Connected output target") && content == "This is wrong"
        ));

        #[cfg(feature = "render")]
        {
            let ai_path = doc
                .add_node(
                    "AiPath",
                    NodePayload::from_params(NodeParams::Ai(Default::default()), false),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let path_target = doc
                .add_path(
                    "Heptagon",
                    duckx_render::svg_to_compound_vector_path(
                        br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect width="80" height="80" fill="#a855f7"/></svg>"##,
                    )
                    .unwrap(),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            doc.connect(prompt_id, SocketKey::TEXT, ai_path, SocketKey::PROMPT)
                .unwrap();
            doc.connect(ai_path, SocketKey::PATH, path_target, SocketKey::PATH)
                .unwrap();

            assert_eq!(
                infer_output_mode(&doc, ai_path, AiOutputMode::Auto),
                AiOutputMode::Svg
            );
            let (_p, _s, p_atts) = collect_inputs(&doc, ai_path, &FsPolicy::Disabled).unwrap();
            assert!(matches!(
                p_atts.as_slice(),
                [AiAttachment::Svg { label, xml }]
                    if label.contains("Connected output target") && xml.contains("<svg")
            ));
        }
    }
}
