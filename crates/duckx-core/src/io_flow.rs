//! File and JSON shapes for [`Flow`] payloads.
//!
//! A flow end names its target with a string. Inside one process that string is
//! an id token (`@index:generation`). Saved packages and the headless JSON API
//! rewrite it to the target's persistent [`crate::Object::key`].

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ObjectId;
use crate::data::{Flow, FlowAnchor, FlowDirection, FlowEnd, FlowPointer, Rgba};
use crate::math::Vec2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileFlowPointer {
    pub(crate) u: f32,
    pub(crate) v: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub(crate) enum FileFlowEnd {
    Object {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pointer: Option<FileFlowPointer>,
    },
    Point {
        point: [f32; 2],
    },
}

impl FileFlowEnd {
    pub(crate) fn target_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Object { target, .. } => Some(target),
            Self::Point { .. } => None,
        }
    }
}

pub(crate) fn flow_target_token(id: ObjectId) -> String {
    format!("@{}:{}", id.index(), id.generation())
}

pub(crate) fn parse_flow_target_token(raw: &str) -> Option<ObjectId> {
    let (index, generation) = raw.strip_prefix('@')?.split_once(':')?;
    ObjectId::from_parts(index.parse().ok()?, generation.parse().ok()?)
}

/// Encodes `end`, naming targets through `name`. Unnamed targets become `fallback` points.
pub(crate) fn end_to_file(
    end: &FlowEnd,
    fallback: Vec2,
    name: &mut dyn FnMut(ObjectId) -> Option<String>,
) -> FileFlowEnd {
    match end {
        FlowEnd::Canvas(p) => FileFlowEnd::Point { point: [p.x, p.y] },
        FlowEnd::Object {
            target,
            anchor,
            pointer,
        } => match name(*target) {
            Some(target) => FileFlowEnd::Object {
                target,
                anchor: (*anchor != FlowAnchor::default()).then(|| anchor.spec()),
                pointer: pointer.as_ref().map(|p| FileFlowPointer {
                    u: p.u,
                    v: p.v,
                    note: p.note.as_deref().map(str::to_owned),
                }),
            },
            None => FileFlowEnd::Point {
                point: [fallback.x, fallback.y],
            },
        },
    }
}

/// Decodes `end`, resolving target names through `resolve`.
pub(crate) fn end_from_file(
    end: FileFlowEnd,
    resolve: &mut dyn FnMut(&str) -> Option<ObjectId>,
) -> Result<FlowEnd, String> {
    Ok(match end {
        FileFlowEnd::Point { point } => FlowEnd::Canvas(Vec2::new(point[0], point[1])),
        FileFlowEnd::Object {
            target,
            anchor,
            pointer,
        } => {
            let id = resolve(&target).ok_or_else(|| format!("unknown flow target `{target}`"))?;
            let anchor = match anchor {
                Some(spec) => FlowAnchor::parse_spec(&spec)
                    .ok_or_else(|| format!("invalid flow anchor `{spec}`"))?,
                None => FlowAnchor::default(),
            };
            FlowEnd::Object {
                target: id,
                anchor,
                pointer: pointer
                    .map(|p| FlowPointer::new(p.u, p.v).with_note(p.note.map(Arc::from))),
            }
        }
    })
}

/// Swaps `end` for a canvas point so the flow can load before its targets
/// exist, returning the original end.
pub(crate) fn take_for_placeholder(end: &mut FileFlowEnd) -> FileFlowEnd {
    std::mem::replace(end, FileFlowEnd::Point { point: [0.0, 0.0] })
}

/// Style fields shared by every flow encoding.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileFlowStyle {
    pub(crate) stroke: Rgba,
    pub(crate) stroke_width: f32,
    #[serde(default)]
    pub(crate) stroke_dashed: bool,
    #[serde(default = "default_dash")]
    pub(crate) stroke_dash_length: f32,
    #[serde(default = "default_dash")]
    pub(crate) stroke_dash_gap: f32,
    #[serde(default = "default_arrow_ratio")]
    pub(crate) arrow_size_ratio: f32,
}

fn default_dash() -> f32 {
    6.0
}

fn default_arrow_ratio() -> f32 {
    Flow::DEFAULT_ARROW_SIZE_RATIO
}

impl Default for FileFlowStyle {
    fn default() -> Self {
        style_to_file(&Flow::new(
            FlowEnd::Canvas(Vec2::ZERO),
            FlowEnd::Canvas(Vec2::ZERO),
        ))
    }
}

pub(crate) fn style_to_file(flow: &Flow) -> FileFlowStyle {
    FileFlowStyle {
        stroke: flow.stroke,
        stroke_width: flow.stroke_width,
        stroke_dashed: flow.stroke_dashed,
        stroke_dash_length: flow.stroke_dash_length,
        stroke_dash_gap: flow.stroke_dash_gap,
        arrow_size_ratio: flow.arrow_size_ratio,
    }
}

pub(crate) fn flow_from_parts(
    start: FlowEnd,
    end: FlowEnd,
    direction: FlowDirection,
    label: Option<String>,
    style: FileFlowStyle,
) -> Flow {
    let mut flow = Flow::new(start, end);
    flow.set_direction(direction);
    flow.set_label(label.as_deref());
    flow.stroke = style.stroke;
    flow.set_stroke_width(style.stroke_width);
    flow.stroke_dashed = style.stroke_dashed;
    flow.stroke_dash_length = style.stroke_dash_length.clamp(1.0, 256.0);
    flow.stroke_dash_gap = style.stroke_dash_gap.clamp(1.0, 256.0);
    flow.arrow_size_ratio = if style.arrow_size_ratio.is_finite() {
        style.arrow_size_ratio.clamp(0.1, 64.0)
    } else {
        Flow::DEFAULT_ARROW_SIZE_RATIO
    };
    flow
}

/// Merges flow `style` JSON fields into `flow`, keeping its ends, direction, and label.
pub(crate) fn apply_style_json(flow: &mut Flow, patch: serde_json::Value) -> Result<(), String> {
    let mut base = serde_json::to_value(style_to_file(flow)).expect("serialize flow style");
    crate::json_merge_patch(&mut base, patch);
    let style: FileFlowStyle =
        serde_json::from_value(base).map_err(|e| format!("invalid flow style: {e}"))?;
    *flow = flow_from_parts(
        flow.start.clone(),
        flow.end.clone(),
        flow.direction(),
        flow.label.as_deref().map(str::to_owned),
        style,
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowJson {
    start: FileFlowEnd,
    end: FileFlowEnd,
    #[serde(default)]
    direction: FlowDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default)]
    style: FileFlowStyle,
}

/// Headless JSON (`kind: "flow"`): `{start, end, direction, label?, style}` with targets named by
/// persistent key. Canvas `point`s are relative to the flow object's translation.
pub fn flow_to_json(document: &crate::Document, flow: &Flow) -> serde_json::Value {
    let mut name = |id: ObjectId| document.object(id).map(|o| o.key().to_string());
    serde_json::to_value(FlowJson {
        start: end_to_file(&flow.start, Vec2::ZERO, &mut name),
        end: end_to_file(&flow.end, Vec2::ZERO, &mut name),
        direction: flow.direction(),
        label: flow.label.as_deref().map(str::to_owned),
        style: style_to_file(flow),
    })
    .expect("serialize flow")
}

/// Parses headless flow JSON. Targets are persistent keys; `"$alias"` values must
/// already be substituted by the caller.
pub fn flow_from_json(
    document: &crate::Document,
    value: serde_json::Value,
) -> Result<Flow, String> {
    let json: FlowJson =
        serde_json::from_value(value).map_err(|e| format!("invalid flow data: {e}"))?;
    let mut resolve = |key: &str| {
        document
            .object_by_key(key)
            .or_else(|| parse_flow_target_token(key))
            .filter(|&id| document.is_flow_target(id))
    };
    let start = end_from_file(json.start, &mut resolve)?;
    let end = end_from_file(json.end, &mut resolve)?;
    Ok(flow_from_parts(start, end, json.direction, json.label, json.style))
}

/// Merges `patch` into flow JSON `base`. `start` and `end` replace wholesale so
/// switching an end between `point` and `target` never mixes the two shapes.
pub fn flow_json_merge_patch(base: &mut serde_json::Value, patch: serde_json::Value) {
    let serde_json::Value::Object(mut patch) = patch else {
        crate::json_merge_patch(base, patch);
        return;
    };
    if let serde_json::Value::Object(map) = base {
        for side in ["start", "end"] {
            if let Some(end) = patch.remove(side) {
                map.insert(side.to_string(), end);
            }
        }
    }
    crate::json_merge_patch(base, serde_json::Value::Object(patch));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip() {
        let id = ObjectId::from_parts(7, 3).unwrap();
        assert_eq!(parse_flow_target_token(&flow_target_token(id)), Some(id));
        assert_eq!(parse_flow_target_token("k123"), None);
    }

    #[test]
    fn untagged_ends_parse_both_shapes() {
        let point: FileFlowEnd = serde_json::from_str(r#"{"point":[1,2]}"#).unwrap();
        assert_eq!(point, FileFlowEnd::Point { point: [1.0, 2.0] });
        let obj: FileFlowEnd =
            serde_json::from_str(r#"{"target":"k1","anchor":"ne","pointer":{"u":0.5,"v":0.25}}"#)
                .unwrap();
        assert!(matches!(obj, FileFlowEnd::Object { ref target, .. } if target == "k1"));
    }

    #[test]
    fn direction_round_trips_arrows_and_json() {
        for (dir, arrows, expected_json) in [
            (FlowDirection::Forward, (false, true), r#""forward""#),
            (FlowDirection::Backward, (true, false), r#""backward""#),
            (FlowDirection::Both, (true, true), r#""both""#),
            (FlowDirection::None, (false, false), r#""none""#),
        ] {
            assert_eq!(FlowDirection::from_arrows(arrows.0, arrows.1), dir);
            assert_eq!(dir.to_arrows(), arrows);
            let encoded = serde_json::to_string(&dir).unwrap();
            assert_eq!(encoded, expected_json);
            let decoded: FlowDirection = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, dir);
            assert_eq!(FlowDirection::parse(dir.as_str()), Some(dir));
        }
    }

    #[test]
    fn json_keeps_direction_and_label_at_top_level_and_rejects_legacy_style_fields() {
        let doc = crate::Document::new();
        let mut flow = Flow::new(
            FlowEnd::Canvas(Vec2::new(0.0, 0.0)),
            FlowEnd::Canvas(Vec2::new(100.0, 0.0)),
        );
        flow.set_direction(FlowDirection::Both);
        flow.set_label(Some("syncs"));

        let json = flow_to_json(&doc, &flow);
        assert_eq!(json["direction"], "both");
        assert_eq!(json["label"], "syncs");
        assert!(json["style"].get("arrow_start").is_none());
        assert!(json["style"].get("arrow_end").is_none());
        assert!(json["style"].get("label").is_none());

        let legacy_style = serde_json::json!({
            "start": { "point": [0.0, 0.0] },
            "end": { "point": [10.0, 0.0] },
            "style": { "arrow_start": true, "arrow_end": false }
        });
        assert!(flow_from_json(&doc, legacy_style).is_err());

        apply_style_json(&mut flow, serde_json::json!({ "stroke_width": 4.0 })).unwrap();
        assert_eq!(flow.direction(), FlowDirection::Both);
        assert_eq!(flow.label.as_deref(), Some("syncs"));
        assert!((flow.stroke_width - 4.0).abs() < 1e-6);
    }
}
