//! Deterministic 2D canvas, layout, and node-graph linter for headless AI workflows.

use serde::Serialize;

use crate::ObjectId;
use crate::data::{
    Document, NodeKind, NodeParams, Payload, Rgba, SocketKey, Text, is_clip_group, is_frame,
};
use crate::math::{Aabb, Vec2};

/// Severity level for a [`LintFinding`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LintSeverity {
    Error,
    Warning,
    Info,
}

impl LintSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// Machine-readable diagnostic identifier for [`LintFinding`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LintCode {
    DegenerateBounds,
    ZeroSize,
    MissingAsset,
    OverflowFrame,
    SiblingOverlap,
    OccludedText,
    TextOverflow,
    LowContrast,
    FlowCrossesObject,
    UnconnectedSink,
    /// Unwired Noise whose width times height is above 2048×2048.
    NoisePixelBudget,
    FlowDetached,
    FlowPointerUnlabeled,
}

impl LintCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DegenerateBounds => "DEGENERATE_BOUNDS",
            Self::ZeroSize => "ZERO_SIZE",
            Self::MissingAsset => "MISSING_ASSET",
            Self::OverflowFrame => "OVERFLOW_FRAME",
            Self::SiblingOverlap => "SIBLING_OVERLAP",
            Self::OccludedText => "OCCLUDED_TEXT",
            Self::TextOverflow => "TEXT_OVERFLOW",
            Self::LowContrast => "LOW_CONTRAST",
            Self::FlowCrossesObject => "FLOW_CROSSES_OBJECT",
            Self::UnconnectedSink => "UNCONNECTED_SINK",
            Self::NoisePixelBudget => "NOISE_PIXEL_BUDGET",
            Self::FlowDetached => "FLOW_DETACHED",
            Self::FlowPointerUnlabeled => "FLOW_POINTER_UNLABELED",
        }
    }
}

/// Unwired Noise above 2048×2048 pixels is expensive to generate headlessly.
const NOISE_UNWIRED_PIXEL_BUDGET: u64 = 2048 * 2048;

/// Single diagnostic emitted by [`lint_document`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintFinding {
    pub code: LintCode,
    pub severity: LintSeverity,
    pub keys: Vec<String>,
    pub message: String,
}

/// Configuration options controlling [`lint_document`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LintOptions {
    pub overlap_tolerance: f32,
    pub check_sibling_overlap: bool,
    pub check_frame_overflow: bool,
    pub check_text_overflow: bool,
    pub check_contrast: bool,
    pub check_flow_crossing: bool,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            overlap_tolerance: 1.0,
            check_sibling_overlap: true,
            check_frame_overflow: true,
            check_text_overflow: true,
            check_contrast: true,
            check_flow_crossing: true,
        }
    }
}

/// Complete deterministic lint output for a [`Document`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintReport {
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub findings: Vec<LintFinding>,
}

impl LintReport {
    /// Returns `"OK lint: 0 findings"` when clean, or a compact human/LLM-readable summary.
    pub fn summary_text(&self) -> String {
        if self.findings.is_empty() {
            return "OK lint: 0 findings".to_string();
        }
        let mut lines = Vec::with_capacity(self.findings.len() + 1);
        lines.push(format!(
            "lint: {} finding(s) ({} error(s), {} warning(s))",
            self.findings.len(),
            self.error_count,
            self.warning_count
        ));
        for finding in &self.findings {
            let keys = if finding.keys.is_empty() {
                String::new()
            } else {
                format!(" [{}]", finding.keys.join(", "))
            };
            lines.push(format!(
                "[{}] {}{}: {}",
                finding.severity.as_str(),
                finding.code.as_str(),
                keys,
                finding.message
            ));
        }
        lines.join("\n")
    }

    /// Compact post-exec critique containing only `Error` and `Warning` findings.
    ///
    /// Returns `None` when there are zero errors/warnings (0 extra tokens on clean edits;
    /// advisory `Info` findings remain available in [`Self::summary_text`] and [`Self::findings`]).
    pub fn critique_text(&self) -> Option<String> {
        let mut lines = Vec::new();
        for finding in &self.findings {
            if !matches!(finding.severity, LintSeverity::Error | LintSeverity::Warning) {
                continue;
            }
            let keys = if finding.keys.is_empty() {
                String::new()
            } else {
                format!(" [{}]", finding.keys.join(", "))
            };
            lines.push(format!(
                "lint[{}|{}]{}: {}",
                finding.severity.as_str(),
                finding.code.as_str(),
                keys,
                finding.message
            ));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

struct LeafItem {
    id: ObjectId,
    parent: Option<ObjectId>,
    key: String,
    payload: Payload,
    aabb: Aabb,
    in_clip_group: bool,
    in_illustration_group: bool,
}

fn srgb_to_linear(c: f32) -> f32 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(rgb: Rgba) -> f32 {
    0.2126 * srgb_to_linear(rgb.r) + 0.7152 * srgb_to_linear(rgb.g) + 0.0722 * srgb_to_linear(rgb.b)
}

fn composite_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba::new(
        fg.r.clamp(0.0, 1.0) * a + bg.r.clamp(0.0, 1.0) * (1.0 - a),
        fg.g.clamp(0.0, 1.0) * a + bg.g.clamp(0.0, 1.0) * (1.0 - a),
        fg.b.clamp(0.0, 1.0) * a + bg.b.clamp(0.0, 1.0) * (1.0 - a),
        1.0,
    )
}

fn contrast_ratio(fg: Rgba, bg: Rgba) -> f32 {
    let eff_fg = composite_over(fg, bg);
    let l1 = relative_luminance(eff_fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn estimated_wrapped_line_count(text: &Text) -> usize {
    let inner_w = (text.width - text.padding.max(0.0) * 2.0).max(1.0);
    let fs = text.font_size.max(1.0);
    let ls = text.letter_spacing.max(0.0);
    let mut total = 0usize;
    for line in text.content.split('\n') {
        let line_w: f32 = line
            .chars()
            .map(|ch| {
                let adv = if ch.is_ascii() { fs * 0.56 } else { fs * 0.92 };
                adv + ls
            })
            .sum();
        let wrapped = if line_w <= inner_w {
            1
        } else {
            (line_w / inner_w).ceil().max(1.0) as usize
        };
        total += wrapped;
    }
    total.max(1)
}

fn is_aabb_finite(aabb: Aabb) -> bool {
    aabb.min.x.is_finite()
        && aabb.min.y.is_finite()
        && aabb.max.x.is_finite()
        && aabb.max.y.is_finite()
}

fn encloses(outer: Aabb, inner: Aabb, tol: f32) -> bool {
    outer.min.x <= inner.min.x + tol
        && outer.min.y <= inner.min.y + tol
        && outer.max.x >= inner.max.x - tol
        && outer.max.y >= inner.max.y - tol
}

/// Directional check: `back` (drawn earlier) is a `Path` or `Image` enclosing `front` (`Text` or `Svg`).
fn is_intentional_label_overlay(back: &LeafItem, front: &LeafItem, tol: f32) -> bool {
    matches!(back.payload, Payload::Path(_) | Payload::Image(_))
        && matches!(front.payload, Payload::Text(_) | Payload::Svg(_))
        && encloses(back.aabb, front.aabb, tol)
}

fn ancestor_chain_ids(doc: &Document, start: ObjectId, out: &mut std::collections::HashSet<ObjectId>) {
    let mut cur = Some(start);
    while let Some(id) = cur {
        if !out.insert(id) {
            break;
        }
        cur = doc.object(id).and_then(|o| o.parent());
    }
}

fn point_strictly_inside(p: Vec2, aabb: Aabb, tol: f32) -> bool {
    if aabb.width() <= tol * 2.0 || aabb.height() <= tol * 2.0 {
        return false;
    }
    p.x > aabb.min.x + tol
        && p.x < aabb.max.x - tol
        && p.y > aabb.min.y + tol
        && p.y < aabb.max.y - tol
}

fn lint_flow(name: &str, key: &str, flow: &crate::data::Flow, findings: &mut Vec<LintFinding>) {
    let loose = [flow.start.target(), flow.end.target()]
        .into_iter()
        .filter(Option::is_none)
        .count();
    if loose > 0 {
        findings.push(LintFinding {
            code: LintCode::FlowDetached,
            severity: LintSeverity::Warning,
            keys: vec![key.to_string()],
            message: format!("Flow `{name}` has {loose} end(s) not attached to an object"),
        });
    }
    let unlabeled = [flow.start.pointer(), flow.end.pointer()]
        .into_iter()
        .flatten()
        .filter(|p| p.note.is_none())
        .count();
    if unlabeled > 0 {
        findings.push(LintFinding {
            code: LintCode::FlowPointerUnlabeled,
            severity: LintSeverity::Info,
            keys: vec![key.to_string()],
            message: format!(
                "Flow `{name}` has {unlabeled} pointer(s) without a note describing the spot"
            ),
        });
    }
}

/// Runs deterministic geometry, asset, layout, and graph checks on `doc`.
pub fn lint_document(doc: &Document, opts: &LintOptions) -> LintReport {
    let tol = if opts.overlap_tolerance.is_finite() {
        opts.overlap_tolerance.max(0.0)
    } else {
        1.0
    };
    let mut findings = Vec::new();
    let mut leaves: Vec<LeafItem> = Vec::new();
    let mut flows: Vec<(ObjectId, String, crate::data::Flow)> = Vec::new();

    for id in doc.stack_order() {
        let Some(obj) = doc.object(id) else {
            continue;
        };
        let Some(payload) = doc.object_payload(id) else {
            continue;
        };
        let key = obj.key().to_string();
        let tf = obj.transform();
        let aabb_opt = doc.world_aabb(id);

        let transform_finite = tf.translation.x.is_finite()
            && tf.translation.y.is_finite()
            && tf.scale.x.is_finite()
            && tf.scale.y.is_finite()
            && tf.rotation.is_finite();
        let bounds_finite = aabb_opt.is_none_or(is_aabb_finite);

        if !transform_finite || !bounds_finite {
            findings.push(LintFinding {
                code: LintCode::DegenerateBounds,
                severity: LintSeverity::Error,
                keys: vec![key.clone()],
                message: format!("Object `{}` has non-finite transform or bounds", obj.name()),
            });
            continue;
        }
        let aabb_opt = doc.object_tight_aabb(id).or(aabb_opt);

        if let Some(aabb) = aabb_opt
            && !matches!(
                payload,
                Payload::Group(_) | Payload::Line(_) | Payload::Flow(_)
            )
            && (aabb.width() <= 1e-3 || aabb.height() <= 1e-3)
        {
            findings.push(LintFinding {
                code: LintCode::ZeroSize,
                severity: LintSeverity::Warning,
                keys: vec![key.clone()],
                message: format!(
                    "Object `{}` has near-zero extent ({:.3}x{:.3})",
                    obj.name(),
                    aabb.width(),
                    aabb.height()
                ),
            });
        }

        match &payload {
            Payload::Image(img) if doc.asset_bytes(img.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "Image `{}` references missing asset `{}`",
                        obj.name(),
                        img.asset
                    ),
                });
            }
            Payload::AnimatedImage(anim) if doc.asset_bytes(anim.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "Animated image `{}` references missing asset `{}`",
                        obj.name(),
                        anim.asset
                    ),
                });
            }
            Payload::Svg(svg) if doc.asset_bytes(svg.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "SVG `{}` references missing asset `{}`",
                        obj.name(),
                        svg.asset
                    ),
                });
            }
            _ => {}
        }

        if let Payload::Flow(flow) = &payload {
            lint_flow(obj.name(), &key, flow, &mut findings);
            if opts.check_flow_crossing {
                flows.push((id, key.clone(), flow.clone()));
            }
        }

        if opts.check_text_overflow
            && let Payload::Text(t) = &payload
            && !t.content.trim().is_empty()
            && t.width.is_finite()
            && t.height.is_finite()
        {
            let lines = estimated_wrapped_line_count(t);
            let needed_h = Text::height_for_lines(lines, t.line_height, t.padding);
            if needed_h > t.height + t.line_height * 0.5 {
                findings.push(LintFinding {
                    code: LintCode::TextOverflow,
                    severity: LintSeverity::Warning,
                    keys: vec![key.clone()],
                    message: format!(
                        "Text `{}` needs ~{:.0}px height for {lines} line(s) but box height is {:.0}px",
                        obj.name(),
                        needed_h,
                        t.height
                    ),
                });
            }
        }

        if let Payload::Node(node) = &payload
            && let NodeParams::Noise(noise) = &node.params
            && doc.effective_input(id, SocketKey::IMAGE).is_none()
        {
            let pixels = u64::from(noise.width) * u64::from(noise.height);
            if pixels > NOISE_UNWIRED_PIXEL_BUDGET {
                findings.push(LintFinding {
                    code: LintCode::NoisePixelBudget,
                    severity: LintSeverity::Warning,
                    keys: vec![key.clone()],
                    message: format!(
                        "Noise `{}` asks for {}×{} pixels ({pixels}) with no image wired, above the {NOISE_UNWIRED_PIXEL_BUDGET} pixel budget",
                        obj.name(),
                        noise.width,
                        noise.height
                    ),
                });
            }
        }

        if let Payload::Node(node) = &payload
            && node.kind() == NodeKind::ImageOutput
            && doc.connections_to(id).is_empty()
        {
            findings.push(LintFinding {
                code: LintCode::UnconnectedSink,
                severity: LintSeverity::Warning,
                keys: vec![key.clone()],
                message: format!("ImageOutput sink `{}` has no connected input", obj.name()),
            });
        }

        if opts.check_frame_overflow
            && let Some(parent_id) = obj.parent()
            && is_frame(doc, parent_id)
            && let Some(child_aabb) = aabb_opt
            && let Some(frame_aabb) = doc.object_tight_aabb(parent_id).or_else(|| doc.world_aabb(parent_id))
            && is_aabb_finite(frame_aabb)
        {
            let overflows = child_aabb.min.x < frame_aabb.min.x - tol
                || child_aabb.min.y < frame_aabb.min.y - tol
                || child_aabb.max.x > frame_aabb.max.x + tol
                || child_aabb.max.y > frame_aabb.max.y + tol;
            if overflows {
                let frame_obj = doc.object(parent_id);
                let frame_key = frame_obj.map(|o| o.key().to_string()).unwrap_or_default();
                let frame_name = frame_obj.map(|o| o.name()).unwrap_or("Container");
                findings.push(LintFinding {
                    code: LintCode::OverflowFrame,
                    severity: LintSeverity::Warning,
                    keys: vec![key.clone(), frame_key],
                    message: format!(
                        "Object `{}` extends outside parent Container `{}`",
                        obj.name(),
                        frame_name
                    ),
                });
            }
        }

        if (opts.check_sibling_overlap || opts.check_contrast || opts.check_flow_crossing)
            && let Some(aabb) = aabb_opt
            && !matches!(
                payload,
                Payload::Frame(_)
                    | Payload::Group(_)
                    | Payload::Line(_)
                    | Payload::Draw(_)
                    | Payload::Flow(_)
            )
        {
            leaves.push(LeafItem {
                id,
                parent: obj.parent(),
                key,
                payload,
                aabb,
                in_clip_group: obj.parent().is_some_and(|p| is_clip_group(doc, p)),
                in_illustration_group: obj
                    .parent()
                    .is_some_and(|p| crate::data::is_vector_illustration_group(doc, p)),
            });
        }
    }

    if opts.check_contrast {
        for i in 0..leaves.len() {
            let item = &leaves[i];
            let Payload::Text(t) = &item.payload else {
                continue;
            };
            if t.content.trim().is_empty() || t.color.a < 0.2 {
                continue;
            }
            let bg = if t.fill.a >= 0.5 {
                Some(t.fill)
            } else {
                let path_bg = leaves[..i].iter().rev().find_map(|back| {
                    if back.parent != item.parent {
                        return None;
                    }
                    let Payload::Path(vp) = &back.payload else {
                        return None;
                    };
                    let fill = vp.fill.as_ref()?.representative_rgba();
                    if fill.a >= 0.5 && encloses(back.aabb, item.aabb, tol) {
                        Some(fill)
                    } else {
                        None
                    }
                });
                path_bg.or_else(|| {
                    let pid = item.parent?;
                    match doc.object_payload_ref(pid)? {
                        Payload::Frame(fr) if fr.fill.a >= 0.5 => Some(fr.fill),
                        _ => None,
                    }
                })
            };
            if let Some(bg_col) = bg {
                let ratio = contrast_ratio(t.color, bg_col);
                if ratio < 3.0 {
                    findings.push(LintFinding {
                        code: LintCode::LowContrast,
                        severity: LintSeverity::Warning,
                        keys: vec![item.key.clone()],
                        message: format!(
                            "Text `{}` has low contrast ratio {:.2}:1 (< 3.0:1) against background",
                            item.key, ratio
                        ),
                    });
                }
            }
        }
    }

    if opts.check_sibling_overlap {
        for i in 0..leaves.len() {
            let back = &leaves[i];
            if back.in_clip_group {
                continue;
            }
            for front in leaves.iter().skip(i + 1) {
                if front.in_clip_group || back.parent != front.parent {
                    continue;
                }
                let ox = back.aabb.max.x.min(front.aabb.max.x) - back.aabb.min.x.max(front.aabb.min.x);
                let oy = back.aabb.max.y.min(front.aabb.max.y) - back.aabb.min.y.max(front.aabb.min.y);
                if ox > tol && oy > tol && !is_intentional_label_overlay(back, front, tol) {
                    if matches!(back.payload, Payload::Text(_))
                        && !matches!(front.payload, Payload::Text(_))
                    {
                        findings.push(LintFinding {
                            code: LintCode::OccludedText,
                            severity: LintSeverity::Warning,
                            keys: vec![front.key.clone(), back.key.clone()],
                            message: format!(
                                "Object `{}` covers Text `{}` in z-order ({:.1}x{:.1})",
                                front.key, back.key, ox, oy
                            ),
                        });
                    } else if !(back.in_illustration_group && front.in_illustration_group) {
                        findings.push(LintFinding {
                            code: LintCode::SiblingOverlap,
                            severity: LintSeverity::Warning,
                            keys: vec![back.key.clone(), front.key.clone()],
                            message: format!(
                                "Sibling objects `{}` and `{}` overlap by {:.1}x{:.1}",
                                back.key, front.key, ox, oy
                            ),
                        });
                    }
                }
            }
        }
    }

    if opts.check_flow_crossing {
        for (flow_id, flow_key, flow) in &flows {
            let Some(geom) = doc.resolve_flow(*flow_id) else {
                continue;
            };
            let mut excluded = std::collections::HashSet::new();
            if let Some(t) = flow.start.target() {
                ancestor_chain_ids(doc, t, &mut excluded);
            }
            if let Some(t) = flow.end.target() {
                ancestor_chain_ids(doc, t, &mut excluded);
            }
            for leaf in &leaves {
                if excluded.contains(&leaf.id) {
                    continue;
                }
                let mut hits = false;
                for k in 1..=15 {
                    let pt = geom.point_at(k as f32 / 16.0);
                    if point_strictly_inside(pt, leaf.aabb, tol) {
                        hits = true;
                        break;
                    }
                }
                if hits {
                    findings.push(LintFinding {
                        code: LintCode::FlowCrossesObject,
                        severity: LintSeverity::Warning,
                        keys: vec![flow_key.clone(), leaf.key.clone()],
                        message: format!(
                            "Flow `{flow_key}` crosses through object `{}`",
                            leaf.key
                        ),
                    });
                }
            }
        }
    }

    let error_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Error)
        .count();
    let warning_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Warning)
        .count();
    LintReport {
        ok: error_count == 0,
        error_count,
        warning_count,
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, NodePayload, NoiseParams, Text, VectorPath};
    use crate::math::{Transform2D, Vec2};

    fn at(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn clean_document_and_intentional_button_label_report_zero_findings() {
        let mut doc = Document::new();
        let frame_id = doc
            .add_frame("Card", Frame::new(300.0, 200.0), at(0.0, 0.0), None)
            .unwrap();
        doc.add_path(
            "BtnBox",
            VectorPath::rectangle(160.0, 64.0, 8.0),
            at(20.0, 20.0),
            Some(frame_id),
        )
        .unwrap();
        let mut label = Text::new("Submit");
        label.width = 120.0;
        doc.add_text("BtnLabel", label, at(40.0, 27.0), Some(frame_id))
            .unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        assert!(report.ok);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert_eq!(report.summary_text(), "OK lint: 0 findings");
    }

    #[test]
    fn detects_overflow_frame_sibling_overlap_unconnected_sink_and_zero_size() {
        let mut doc = Document::new();
        let frame_id = doc
            .add_frame("Panel", Frame::new(100.0, 100.0), at(0.0, 0.0), None)
            .unwrap();
        doc.add_path(
            "Outside",
            VectorPath::rectangle(60.0, 40.0, 0.0),
            at(70.0, 20.0),
            Some(frame_id),
        )
        .unwrap();

        doc.add_path(
            "BoxA",
            VectorPath::rectangle(80.0, 80.0, 0.0),
            at(300.0, 0.0),
            None,
        )
        .unwrap();
        doc.add_path(
            "BoxB",
            VectorPath::rectangle(80.0, 80.0, 0.0),
            at(330.0, 20.0),
            None,
        )
        .unwrap();

        let mut t1 = Text::new("Title");
        t1.width = 100.0;
        doc.add_text("T1", t1, at(0.0, 300.0), None).unwrap();
        let mut t2 = Text::new("Subtitle");
        t2.width = 100.0;
        doc.add_text("T2", t2, at(10.0, 305.0), None).unwrap();

        doc.add_node(
            "Sink",
            NodePayload::new(NodeKind::ImageOutput),
            at(500.0, 0.0),
            None,
        )
        .unwrap();

        let zero = VectorPath::try_new(
            vec![
                crate::data::PathPoint::corner(Vec2::ZERO),
                crate::data::PathPoint::corner(Vec2::ZERO),
            ],
            true,
        )
        .unwrap();
        doc.add_path("Zero", zero, at(700.0, 0.0), None).unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        let codes: Vec<LintCode> = report.findings.iter().map(|f| f.code).collect();
        assert!(codes.contains(&LintCode::OverflowFrame), "{codes:?}");
        assert!(codes.contains(&LintCode::SiblingOverlap), "{codes:?}");
        assert!(codes.contains(&LintCode::UnconnectedSink), "{codes:?}");
        assert!(codes.contains(&LintCode::ZeroSize), "{codes:?}");
        assert_eq!(
            codes
                .iter()
                .filter(|&&c| c == LintCode::SiblingOverlap)
                .count(),
            2
        );
    }

    #[test]
    fn noise_pixel_budget_warns_only_for_a_large_unwired_node() {
        let mut doc = Document::new();
        doc.add_node(
            "Quiet",
            NodePayload::new(NodeKind::Noise),
            at(0.0, 0.0),
            None,
        )
        .unwrap();
        doc.add_node(
            "Huge",
            NodePayload::from_params(
                NodeParams::Noise(NoiseParams {
                    width: 4096,
                    height: 4096,
                    ..NoiseParams::default()
                }),
                false,
            ),
            at(800.0, 0.0),
            None,
        )
        .unwrap();
        let driven = doc
            .add_node(
                "Driven",
                NodePayload::from_params(
                    NodeParams::Noise(NoiseParams {
                        width: 4096,
                        height: 4096,
                        ..NoiseParams::default()
                    }),
                    false,
                ),
                at(1600.0, 0.0),
                None,
            )
            .unwrap();
        let page = doc
            .add_node(
                "Page",
                NodePayload::new(NodeKind::Blank),
                at(0.0, 800.0),
                None,
            )
            .unwrap();
        doc.connect(page, SocketKey::IMAGE, driven, SocketKey::IMAGE)
            .unwrap();
        doc.add_node(
            "Exact",
            NodePayload::from_params(
                NodeParams::Noise(NoiseParams {
                    width: 2048,
                    height: 2048,
                    ..NoiseParams::default()
                }),
                false,
            ),
            at(2400.0, 0.0),
            None,
        )
        .unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        let hits: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.code == LintCode::NoisePixelBudget)
            .collect();
        assert_eq!(hits.len(), 1, "{:?}", report.findings);
        assert!(hits[0].message.contains("Huge"));
        assert!(hits[0].message.contains("4096"));
    }

    #[test]
    fn critique_text_is_silent_when_clean_or_info_only_and_formats_warnings() {
        let mut doc = Document::new();
        doc.add_path(
            "Box",
            VectorPath::rectangle(120.0, 60.0, 0.0),
            at(0.0, 0.0),
            None,
        )
        .unwrap();
        let clean = lint_document(&doc, &LintOptions::default());
        assert_eq!(clean.critique_text(), None);

        // Info-only finding (unlabeled flow pointer) must stay silent in critique_text.
        let mut info_doc = Document::new();
        let a = info_doc
            .add_path("A", VectorPath::rectangle(80.0, 40.0, 0.0), at(0.0, 0.0), None)
            .unwrap();
        let b = info_doc
            .add_path("B", VectorPath::rectangle(80.0, 40.0, 0.0), at(200.0, 0.0), None)
            .unwrap();
        let flow = crate::data::Flow::new(
            crate::data::FlowEnd::attached(a, crate::data::FlowAnchor::default()),
            crate::data::FlowEnd::Object {
                target: b,
                anchor: crate::data::FlowAnchor::default(),
                pointer: Some(crate::data::FlowPointer::new(0.5, 0.5)),
            },
        );
        info_doc.add_flow("link", flow).unwrap();
        let info_rep = lint_document(&info_doc, &LintOptions::default());
        assert_eq!(info_rep.error_count, 0);
        assert_eq!(info_rep.warning_count, 0);
        assert!(!info_rep.findings.is_empty());
        assert_eq!(info_rep.critique_text(), None);
        assert!(info_rep.summary_text().contains("FLOW_POINTER_UNLABELED"));

        // Warning findings (overflow & overlap) must appear in critique_text.
        let mut bad_doc = Document::new();
        let frame_id = bad_doc
            .add_frame("Panel", Frame::new(100.0, 100.0), at(0.0, 0.0), None)
            .unwrap();
        bad_doc
            .add_path(
                "Out",
                VectorPath::rectangle(60.0, 40.0, 0.0),
                at(70.0, 10.0),
                Some(frame_id),
            )
            .unwrap();
        bad_doc
            .add_path("X", VectorPath::rectangle(60.0, 40.0, 0.0), at(200.0, 0.0), None)
            .unwrap();
        bad_doc
            .add_path("Y", VectorPath::rectangle(60.0, 40.0, 0.0), at(220.0, 10.0), None)
            .unwrap();
        let bad_rep = lint_document(&bad_doc, &LintOptions::default());
        let crit = bad_rep.critique_text().expect("expected critique");
        assert!(crit.contains("lint[warning|OVERFLOW_FRAME]"), "{crit}");
        assert!(crit.contains("lint[warning|SIBLING_OVERLAP]"), "{crit}");
    }

    #[test]
    fn detects_text_overflow_low_contrast_occluded_text_and_flow_crossing() {
        // 1. TextOverflow: long wrapped content inside a short fixed box.
        let mut to_doc = Document::new();
        let mut long_t = Text::new("This is a very long text line that definitely wraps multiple times inside a narrow box");
        long_t.width = 100.0;
        long_t.height = 24.0;
        to_doc.add_text("Wrapped", long_t, at(0.0, 0.0), None).unwrap();
        let to_rep = lint_document(&to_doc, &LintOptions::default());
        assert!(
            to_rep.findings.iter().any(|f| f.code == LintCode::TextOverflow),
            "{:?}",
            to_rep.findings
        );

        // 2. LowContrast: dark text on dark button fill, clean white on dark blue, unbacked root skipped.
        let mut lc_doc = Document::new();
        let mut dark_btn = VectorPath::rectangle(180.0, 80.0, 8.0);
        dark_btn.fill = Some(crate::Paint::Solid(Rgba::new(0.08, 0.08, 0.1, 1.0)));
        lc_doc.add_path("DarkBtn", dark_btn, at(0.0, 0.0), None).unwrap();
        let mut bad_lbl = Text::new("Hard to read");
        bad_lbl.width = 140.0;
        bad_lbl.height = 32.0;
        bad_lbl.color = Rgba::new(0.15, 0.15, 0.18, 1.0);
        lc_doc.add_text("BadLbl", bad_lbl, at(20.0, 20.0), None).unwrap();

        let mut ok_btn = VectorPath::rectangle(180.0, 80.0, 8.0);
        ok_btn.fill = Some(crate::Paint::Solid(Rgba::new(0.1, 0.25, 0.7, 1.0)));
        lc_doc.add_path("OkBtn", ok_btn, at(300.0, 0.0), None).unwrap();
        let mut ok_lbl = Text::new("Readable");
        ok_lbl.width = 140.0;
        ok_lbl.height = 32.0;
        ok_lbl.color = Rgba::new(1.0, 1.0, 1.0, 1.0);
        lc_doc.add_text("OkLbl", ok_lbl, at(320.0, 20.0), None).unwrap();

        let mut unbacked = Text::new("Root text");
        unbacked.width = 120.0;
        lc_doc.add_text("Unbacked", unbacked, at(600.0, 0.0), None).unwrap();

        let lc_rep = lint_document(&lc_doc, &LintOptions::default());
        let lc_hits: Vec<_> = lc_rep
            .findings
            .iter()
            .filter(|f| f.code == LintCode::LowContrast)
            .collect();
        assert_eq!(lc_hits.len(), 1, "{:?}", lc_rep.findings);

        // 3. OccludedText: Path drawn AFTER Text triggers OCCLUDED_TEXT.
        let mut oc_doc = Document::new();
        let mut hidden = Text::new("Hidden");
        hidden.width = 100.0;
        oc_doc.add_text("Hidden", hidden, at(20.0, 20.0), None).unwrap();
        oc_doc
            .add_path("Cover", VectorPath::rectangle(160.0, 80.0, 0.0), at(0.0, 0.0), None)
            .unwrap();
        let oc_rep = lint_document(&oc_doc, &LintOptions::default());
        assert!(
            oc_rep.findings.iter().any(|f| f.code == LintCode::OccludedText),
            "{:?}",
            oc_rep.findings
        );

        // 4. FlowCrossesObject: flow between left and right crosses middle obstacle.
        let mut fc_doc = Document::new();
        let left = fc_doc
            .add_path("Left", VectorPath::rectangle(80.0, 60.0, 0.0), at(0.0, 0.0), None)
            .unwrap();
        let mid = fc_doc
            .add_path("Mid", VectorPath::rectangle(80.0, 60.0, 0.0), at(200.0, 0.0), None)
            .unwrap();
        let right = fc_doc
            .add_path("Right", VectorPath::rectangle(80.0, 60.0, 0.0), at(400.0, 0.0), None)
            .unwrap();
        let flow = crate::data::Flow::new(
            crate::data::FlowEnd::attached(left, crate::data::FlowAnchor::default()),
            crate::data::FlowEnd::attached(right, crate::data::FlowAnchor::default()),
        );
        fc_doc.add_flow("f", flow).unwrap();
        let fc_rep = lint_document(&fc_doc, &LintOptions::default());
        let mid_key = fc_doc.object(mid).unwrap().key();
        assert!(
            fc_rep
                .findings
                .iter()
                .any(|f| f.code == LintCode::FlowCrossesObject && f.keys.contains(&mid_key.to_string())),
            "{:?}",
            fc_rep.findings
        );
    }

    #[test]
    fn suppresses_sibling_overlap_inside_vector_illustration_groups() {
        let mut doc = Document::new();
        let group = doc
            .add_group(
                "Mascot",
                crate::data::Group::new(100.0, 100.0),
                at(0.0, 0.0),
                None,
            )
            .unwrap();
        doc.add_path(
            "Body",
            VectorPath::rectangle(100.0, 100.0, 0.0),
            at(0.0, 0.0),
            Some(group),
        )
        .unwrap();
        doc.add_path(
            "Eye",
            VectorPath::rectangle(20.0, 20.0, 0.0),
            at(30.0, 30.0),
            Some(group),
        )
        .unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        assert!(
            !report
                .findings
                .iter()
                .any(|f| f.code == LintCode::SiblingOverlap),
            "unexpected SIBLING_OVERLAP inside pure vector group: {:?}",
            report.findings
        );

        // Mixed group containing Text + overlapping Path still reports overlap/occlusion.
        let mut mixed_doc = Document::new();
        let mixed_group = mixed_doc
            .add_group(
                "Mixed",
                crate::data::Group::new(100.0, 100.0),
                at(0.0, 0.0),
                None,
            )
            .unwrap();
        mixed_doc
            .add_path(
                "Bg",
                VectorPath::rectangle(100.0, 100.0, 0.0),
                at(0.0, 0.0),
                Some(mixed_group),
            )
            .unwrap();
        let mut lbl = Text::new("Hi");
        lbl.width = 40.0;
        mixed_doc
            .add_text("Lbl", lbl, at(20.0, 20.0), Some(mixed_group))
            .unwrap();
        mixed_doc
            .add_path(
                "Top",
                VectorPath::rectangle(80.0, 80.0, 0.0),
                at(10.0, 10.0),
                Some(mixed_group),
            )
            .unwrap();
        let mixed_report = lint_document(&mixed_doc, &LintOptions::default());
        assert!(
            mixed_report
                .findings
                .iter()
                .any(|f| matches!(f.code, LintCode::SiblingOverlap | LintCode::OccludedText)),
            "expected overlap/occlusion in mixed group: {:?}",
            mixed_report.findings
        );
    }
}
