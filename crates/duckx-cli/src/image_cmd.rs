//! `image` subcommand (`flip` and `crop`) backed by `duckx_render::image_ops`.

use std::path::PathBuf;

use duckx_core::{
    AddObject, NewObject, ObjectId, OpResult, Payload, ReplaceImageBytes, ReplaceImageItem,
    SaveOptions, Session, Transform2D, Vec2, save_duckx_to_path,
};
use duckx_render::{
    FlipAxis, crop_image_bytes, decode_image_bytes, encode_animation_frame_png, flip_image_bytes,
};

use crate::{CliError, load_package_for_mutation};

fn parse_rect(raw: &str) -> Result<(u32, u32, u32, u32), CliError> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(CliError::usage(
            "`--rect` requires 4 comma-separated integers: x1,y1,x2,y2",
        ));
    }
    let parse_u32 = |s: &str| {
        s.parse::<u32>()
            .map_err(|_| CliError::usage(format!("Invalid pixel coordinate `{s}` in `--rect`")))
    };
    Ok((
        parse_u32(parts[0])?,
        parse_u32(parts[1])?,
        parse_u32(parts[2])?,
        parse_u32(parts[3])?,
    ))
}

fn parse_axis(raw: &str) -> Result<FlipAxis, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "h" | "horizontal" => Ok(FlipAxis::Horizontal),
        "v" | "vertical" => Ok(FlipAxis::Vertical),
        other => Err(CliError::usage(format!(
            "Invalid flip axis `{other}` (expected horizontal|h or vertical|v)"
        ))),
    }
}

fn resolve_image_object(
    session: &Session,
    key: Option<&str>,
) -> Result<(ObjectId, duckx_core::Image, Vec<u8>), CliError> {
    let key = key.ok_or_else(|| CliError::usage("Missing `--key <object-key>`"))?;
    let id = session
        .document()
        .object_by_key(key)
        .ok_or_else(|| CliError::not_found(format!("Object key `{key}` not found")))?;
    let Some(Payload::Image(img)) = session.document().object_payload(id) else {
        return Err(CliError::usage(format!("Object `{key}` is not an Image")));
    };
    let bytes = session
        .document()
        .asset_bytes(img.asset)
        .ok_or_else(|| CliError::not_found(format!("Missing asset bytes for `{key}`")))?
        .to_vec();
    Ok((id, img, bytes))
}

pub(crate) fn cmd_image(args: &[String]) -> Result<String, CliError> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "Missing `image` subcommand (expected `flip`, `crop`, or `extract-frame`)",
        ));
    };
    match sub {
        "flip" => cmd_image_flip(&args[1..]),
        "crop" => cmd_image_crop(&args[1..]),
        "extract-frame" => cmd_image_extract_frame(&args[1..]),
        other => Err(CliError::usage(format!(
            "Unknown `image` subcommand `{other}` (expected `flip`, `crop`, or `extract-frame`)"
        ))),
    }
}

fn cmd_image_flip(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut key: Option<String> = None;
    let mut axis: Option<FlipAxis> = None;
    let mut allow_recovery = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--key`"))?;
                key = Some(v.clone());
            }
            "--axis" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--axis`"))?;
                axis = Some(parse_axis(v)?);
            }
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--allow-recovery" => allow_recovery = true,
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `image flip`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `image flip`",
                    ));
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `image flip`"))?;
    let axis = axis.ok_or_else(|| CliError::usage("Missing `--axis <h|v>` for `image flip`"))?;
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let loaded = load_package_for_mutation(&input, allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);

    let (id, _, src_bytes) = resolve_image_object(&session, key.as_deref())?;
    let flipped_bytes = flip_image_bytes(&src_bytes, None, axis).map_err(CliError::render)?;
    let key_str = session
        .document()
        .object(id)
        .map(|o| o.key().to_string())
        .unwrap_or_default();

    match session.exec(ReplaceImageBytes {
        items: vec![ReplaceImageItem {
            id,
            bytes: flipped_bytes,
            size: None,
            transform: None,
        }],
    }) {
        OpResult::Done(_) => {}
        OpResult::Rejected(r) => return Err(CliError::exec(format!("flip rejected: {r:?}"))),
    }

    let options = SaveOptions {
        view: loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        }),
        selection: session.selection().iter().collect(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    crate::backup_existing_file_best_effort(&out_path);
    save_duckx_to_path(&out_path, session.document(), options)
        .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", out_path.display())))?;

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "key": key_str,
            "axis": match axis { FlipAxis::Horizontal => "horizontal", FlipAxis::Vertical => "vertical" },
            "out": out_path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Flipped `{key_str}` and saved to {}",
            out_path.display()
        ))
    }
}

fn cmd_image_crop(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut key: Option<String> = None;
    let mut rect: Option<(u32, u32, u32, u32)> = None;
    let mut in_place = false;
    let mut allow_recovery = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--key`"))?;
                key = Some(v.clone());
            }
            "--rect" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--rect`"))?;
                rect = Some(parse_rect(v)?);
            }
            "--in-place" => in_place = true,
            "--allow-recovery" => allow_recovery = true,
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `image crop`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `image crop`",
                    ));
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `image crop`"))?;
    let (x1, y1, x2, y2) =
        rect.ok_or_else(|| CliError::usage("Missing `--rect x1,y1,x2,y2` for `image crop`"))?;
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let loaded = load_package_for_mutation(&input, allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);

    let (id, img, src_bytes) = resolve_image_object(&session, key.as_deref())?;
    let decoded = decode_image_bytes(&src_bytes).map_err(CliError::render)?;
    let cropped_bytes =
        crop_image_bytes(&src_bytes, Some(&decoded), x1, y1, x2, y2).map_err(CliError::render)?;

    let sw = decoded.width.max(1) as f32;
    let sh = decoded.height.max(1) as f32;
    let cw = (x2 - x1) as f32;
    let ch = (y2 - y1) as f32;
    let out_w = (img.width * (cw / sw)).max(1.0);
    let out_h = (img.height * (ch / sh)).max(1.0);

    let result_key = if in_place {
        match session.exec(ReplaceImageBytes {
            items: vec![ReplaceImageItem {
                id,
                bytes: cropped_bytes,
                size: Some((out_w, out_h)),
                transform: None,
            }],
        }) {
            OpResult::Done(_) => {}
            OpResult::Rejected(r) => return Err(CliError::exec(format!("crop rejected: {r:?}"))),
        }
        session
            .document()
            .object(id)
            .map(|o| o.key().to_string())
            .unwrap_or_default()
    } else {
        let obj = session
            .document()
            .object(id)
            .ok_or_else(|| CliError::not_found("Source object missing"))?;
        let base_name = obj.name().trim();
        let new_name = if base_name.is_empty() {
            "Image-crop".to_string()
        } else {
            format!("{base_name}-crop")
        };
        let parent = obj.parent();
        let src_transform = obj.transform();
        let src_aabb = session
            .document()
            .world_aabb(id)
            .unwrap_or_else(|| src_transform.world_aabb(Vec2::new(img.width, img.height)));
        let new_id = match session.exec(AddObject {
            name: new_name,
            object: NewObject::Image {
                width: out_w,
                height: out_h,
                bytes: cropped_bytes,
            },
            transform: Transform2D {
                translation: Vec2::new(src_aabb.max.x + 24.0, src_aabb.min.y),
                rotation: src_transform.rotation,
                scale: src_transform.scale,
            },
            parent,
        }) {
            OpResult::Done(new_id) => new_id,
            OpResult::Rejected(r) => return Err(CliError::exec(format!("crop rejected: {r:?}"))),
        };
        session
            .document()
            .object(new_id)
            .map(|o| o.key().to_string())
            .unwrap_or_default()
    };

    let options = SaveOptions {
        view: loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        }),
        selection: session.selection().iter().collect(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    crate::backup_existing_file_best_effort(&out_path);
    save_duckx_to_path(&out_path, session.document(), options)
        .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", out_path.display())))?;

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "key": result_key,
            "in_place": in_place,
            "pixel_width": x2 - x1,
            "pixel_height": y2 - y1,
            "out": out_path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Cropped to {}x{} (key `{result_key}`) and saved to {}",
            x2 - x1,
            y2 - y1,
            out_path.display()
        ))
    }
}

fn cmd_image_extract_frame(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut key: Option<String> = None;
    let mut frame_override: Option<u32> = None;
    let mut allow_recovery = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--key`"))?;
                key = Some(v.clone());
            }
            "--frame" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--frame`"))?;
                let parsed: u32 = v
                    .parse()
                    .map_err(|_| CliError::usage(format!("Invalid frame index `{v}`")))?;
                frame_override = Some(parsed);
            }
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing path after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--allow-recovery" => allow_recovery = true,
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `image extract-frame`"
                )));
            }
            arg => {
                if input.is_some() {
                    return Err(CliError::usage(format!("Unexpected argument `{arg}`")));
                }
                input = Some(PathBuf::from(arg));
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing input `.duckx` path"))?;
    let out_path = out_path.unwrap_or_else(|| input.clone());
    let key_str = key.ok_or_else(|| CliError::usage("Missing `--key <object-key>`"))?;

    let loaded = load_package_for_mutation(&input, allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);

    let id = session
        .document()
        .object_by_key(&key_str)
        .ok_or_else(|| CliError::not_found(format!("Object key `{key_str}` not found")))?;
    let Some(Payload::AnimatedImage(anim)) = session.document().object_payload(id) else {
        return Err(CliError::usage(format!(
            "Object `{key_str}` is not an AnimatedImage"
        )));
    };
    let bytes = session
        .document()
        .asset_bytes(anim.asset)
        .ok_or_else(|| CliError::not_found(format!("Missing asset bytes for `{key_str}`")))?;
    let target_frame = frame_override.unwrap_or(anim.current_frame) as usize;
    let (png_bytes, px_w, px_h) =
        encode_animation_frame_png(&bytes, target_frame).map_err(CliError::render)?;

    let obj = session
        .document()
        .object(id)
        .ok_or_else(|| CliError::not_found("Source object missing"))?;
    let base_name = obj.name().trim();
    let new_name = if base_name.is_empty() {
        format!("Frame {}", target_frame + 1)
    } else {
        format!("{base_name} (Frame {})", target_frame + 1)
    };
    let parent = obj.parent();
    let src_transform = obj.transform();
    let src_aabb = session
        .document()
        .world_aabb(id)
        .unwrap_or_else(|| src_transform.world_aabb(Vec2::new(anim.width, anim.height)));
    let new_id = match session.exec(AddObject {
        name: new_name,
        object: NewObject::Image {
            width: anim.width,
            height: anim.height,
            bytes: png_bytes,
        },
        transform: Transform2D {
            translation: Vec2::new(src_aabb.max.x + 24.0, src_aabb.min.y),
            rotation: 0.0,
            scale: src_transform.scale,
        },
        parent,
    }) {
        OpResult::Done(new_id) => new_id,
        OpResult::Rejected(r) => {
            return Err(CliError::exec(format!("extract-frame rejected: {r:?}")));
        }
    };
    let result_key = session
        .document()
        .object(new_id)
        .map(|o| o.key().to_string())
        .unwrap_or_default();

    let options = SaveOptions {
        view: loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        }),
        selection: session.selection().iter().collect(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    crate::backup_existing_file_best_effort(&out_path);
    save_duckx_to_path(&out_path, session.document(), options)
        .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", out_path.display())))?;

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "key": result_key,
            "frame": target_frame,
            "pixel_width": px_w,
            "pixel_height": px_h,
            "out": out_path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Extracted frame {} ({px_w}x{px_h}, key `{result_key}`) and saved to {}",
            target_frame + 1,
            out_path.display()
        ))
    }
}
