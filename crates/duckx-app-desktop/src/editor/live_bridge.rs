//! Loopback Live AI Bridge listener, zero-token derived multi-agent AI cursors,
//! live Bezier Path/Flow draw-in choreography, Box-Draft drag previews,
//! decoupled playback queues, Follow-per-agent camera, and Floating Island presence bar.
//!
//! External CLI/MCP clients discover this window via [`duckx_core::live`] manifests under
//! `AppPaths::live_dir()` and send ordinary `duckx_core::Command` batches over loopback TCP NDJSON.
//! Commands commit immediately to [`Session`] so every AI can think in parallel while the desktop UI
//! plays back derived cursor choreography and staged object reveals at 60fps.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use duckx_core::live::{
    DerivedCursorStep, LIVE_MAX_LINE_BYTES, LIVE_PROTOCOL_VERSION, LiveContextSnapshot,
    LiveInstanceInfo, LiveRequest, LiveResponse, LiveSelectionItem, LiveViewportSnapshot,
    LiveWireRequest, extract_derived_cursor_steps, generate_live_token, now_epoch_ms,
    remove_instance_manifest, write_instance_manifest,
};
use duckx_core::{
    Aabb, CommandResult, Document, FsPolicy, InspectOptions, LintOptions, ObjectId, Payload, Rgba,
    SaveOptions, Vec2, collect_subtree_ids, flows_text, inspect_document_with_options,
    inspect_flows, inspect_object_with_options, inspect_subtree_with_options, lint_document,
    resolve_object_reference, save_duckx_to_path,
};
use futures::StreamExt;
use futures::channel::mpsc as async_mpsc;
use gpui::{
    AnyElement, AssetSource, BoxShadow, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathBuilder, RenderImage, SharedString, Styled, Window, canvas, div, img, point,
    px,
};
use gpui_duckx::{
    Appearance, Button, Color, Density, Elevation, FilesystemAssets, Frame, Icon, IconVariant,
    SurfaceKind, Text as UiText, Theme,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImgRgba};
use serde_json::json;
use smallvec::SmallVec;

use super::Editor;
use super::color_palette::floating_drag_shadows;

const CURSOR_ICON_PX: u32 = 44;
const CURSOR_SHADOW_CACHE_LIMIT: usize = 4;

const IDLE_HIDE_AFTER: Duration = Duration::from_secs(20);
const PULSE_DURATION: Duration = Duration::from_millis(360);
const ANIM_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const BEZIER_SUBDIVISIONS: usize = 16;
const FLOW_SUBDIVISIONS: usize = 24;

struct LiveInbound {
    request: LiveRequest,
    reply: mpsc::SyncSender<LiveResponse>,
}

/// Client-side draw choreography derived strictly from post-exec document geometry (0 extra tokens).
#[derive(Clone, Debug)]
enum DrawGesture {
    PathTrace {
        polylines: Vec<Vec<Vec2>>,
        total_len: f32,
        stroke_color: Option<Rgba>,
        stroke_width: f32,
    },
    FlowTrace {
        polyline: Vec<Vec2>,
        total_len: f32,
        stroke_color: Option<Rgba>,
        stroke_width: f32,
    },
    BoxDraft {
        bounds: Aabb,
    },
    PointFocus {
        target: Vec2,
    },
}

impl DrawGesture {
    fn start_point(&self) -> Vec2 {
        match self {
            Self::PathTrace { polylines, .. } => polylines
                .iter()
                .find_map(|p| p.first().copied())
                .unwrap_or(Vec2::ZERO),
            Self::FlowTrace { polyline, .. } => polyline.first().copied().unwrap_or(Vec2::ZERO),
            Self::BoxDraft { bounds } => bounds.min,
            Self::PointFocus { target } => *target,
        }
    }

    fn end_point(&self) -> Vec2 {
        match self {
            Self::PathTrace { polylines, .. } => polylines
                .iter()
                .rev()
                .find_map(|p| p.last().copied())
                .unwrap_or(Vec2::ZERO),
            Self::FlowTrace { polyline, .. } => polyline.last().copied().unwrap_or(Vec2::ZERO),
            Self::BoxDraft { bounds } => bounds.max,
            Self::PointFocus { target } => *target,
        }
    }

    fn is_instant_after_approach(&self) -> bool {
        matches!(self, Self::PointFocus { .. })
    }

    fn base_draw_ms(&self) -> f32 {
        match self {
            Self::PathTrace { total_len, .. } => {
                // Comfortable drawing pace proportional to curve length, capped cleanly.
                (480.0 + total_len * 0.45).clamp(560.0, 920.0)
            }
            Self::FlowTrace { .. } => 420.0,
            Self::BoxDraft { .. } => 340.0,
            Self::PointFocus { .. } => 0.0,
        }
    }
}

#[derive(Clone, Debug)]
struct QueuedCursorStep {
    highlight_bounds: Option<Aabb>,
    object_id: Option<ObjectId>,
    is_created: bool,
    action_label: String,
    batch_label: Option<String>,
    gesture: DrawGesture,
}

#[derive(Clone, Debug)]
enum StepPhase {
    Approach {
        from: Vec2,
        to: Vec2,
        arc: Vec2,
        started_at: Instant,
        duration: Duration,
    },
    Draw {
        started_at: Instant,
        duration: Duration,
        progress: f32,
    },
}

#[derive(Clone, Debug)]
struct ActiveAgentStep {
    highlight_bounds: Option<Aabb>,
    object_id: Option<ObjectId>,
    action_label: String,
    batch_label: Option<String>,
    gesture: DrawGesture,
    phase: StepPhase,
}

#[derive(Clone, Debug)]
struct ArrivalPulse {
    bounds: Aabb,
    started_at: Instant,
}

struct AgentTrack {
    name: String,
    color_slot: usize,
    custom_color: Option<Color>,
    status_text: Option<String>,
    last_activity_at: Instant,
    cursor_world: Option<Vec2>,
    active_step: Option<ActiveAgentStep>,
    queue: VecDeque<QueuedCursorStep>,
    pending_reveal: HashSet<ObjectId>,
    arrival_pulses: Vec<ArrivalPulse>,
    dismissed: bool,
}

impl AgentTrack {
    fn new(name: String, color_slot: usize, now: Instant) -> Self {
        Self {
            name,
            color_slot,
            custom_color: None,
            status_text: None,
            last_activity_at: now,
            cursor_world: None,
            active_step: None,
            queue: VecDeque::new(),
            pending_reveal: HashSet::new(),
            arrival_pulses: Vec::new(),
            dismissed: false,
        }
    }

    fn pending_count(&self) -> usize {
        self.queue.len() + usize::from(self.active_step.is_some())
    }

    fn is_visible(&self, now: Instant) -> bool {
        if self.dismissed && self.active_step.is_none() && self.queue.is_empty() {
            return false;
        }
        if self.active_step.is_some() || !self.queue.is_empty() || !self.arrival_pulses.is_empty() {
            return true;
        }
        now.saturating_duration_since(self.last_activity_at) < IDLE_HIDE_AFTER
    }

    fn needs_animation(&self, now: Instant) -> bool {
        self.active_step.is_some()
            || !self.queue.is_empty()
            || !self.arrival_pulses.is_empty()
            || (now.saturating_duration_since(self.last_activity_at) < IDLE_HIDE_AFTER && false)
    }

    fn label(&self) -> String {
        if let Some(active) = &self.active_step {
            let detail = active
                .batch_label
                .as_deref()
                .unwrap_or(&active.action_label);
            format!("{} · {detail}", self.name)
        } else if let Some(status) = self.status_text.as_deref() {
            format!("{} · {status}", self.name)
        } else {
            self.name.clone()
        }
    }

    fn spawn_anchor(&self, viewport_center: Vec2) -> Vec2 {
        let slot = self.color_slot as f32;
        Vec2::new(
            viewport_center.x + slot * 42.0,
            viewport_center.y - slot * 28.0 - 64.0,
        )
    }

    fn start_next_step(&mut self, now: Instant, speed_multiplier: f32, viewport_center: Vec2) {
        let Some(next) = self.queue.pop_front() else {
            self.active_step = None;
            return;
        };
        let queue_len = self.queue.len() + 1;
        let start = self
            .cursor_world
            .unwrap_or_else(|| self.spawn_anchor(viewport_center));
        let target = next.gesture.start_point();
        let dx = target.x - start.x;
        let dy = target.y - start.y;
        let dist = (dx * dx + dy * dy).sqrt();
        let arc = if dist > 1.0 {
            let mag = (dist * 0.14).clamp(6.0, 38.0);
            Vec2::new(-dy / dist * mag, dx / dist * mag)
        } else {
            Vec2::ZERO
        };

        let scale = pacing_scale(queue_len, speed_multiplier);
        let approach_ms = ((260.0 + (dist * 0.08).clamp(-30.0, 80.0)) * scale).clamp(24.0, 420.0);

        self.cursor_world = Some(start);
        if let Some(label) = next.batch_label.clone() {
            self.status_text = Some(label);
        }
        self.active_step = Some(ActiveAgentStep {
            highlight_bounds: next.highlight_bounds,
            object_id: next.object_id,
            action_label: next.action_label,
            batch_label: next.batch_label,
            gesture: next.gesture,
            phase: StepPhase::Approach {
                from: start,
                to: target,
                arc,
                started_at: now,
                duration: Duration::from_millis(approach_ms.round() as u64),
            },
        });
    }

    fn tick(&mut self, now: Instant, speed_multiplier: f32, viewport_center: Vec2) {
        self.arrival_pulses
            .retain(|p| now.saturating_duration_since(p.started_at) < PULSE_DURATION);

        let Some(mut active) = self.active_step.take() else {
            return;
        };

        match active.phase.clone() {
            StepPhase::Approach {
                from,
                to,
                arc,
                started_at,
                duration,
            } => {
                let dur = duration.as_secs_f32().max(0.001);
                let t = (now.saturating_duration_since(started_at).as_secs_f32() / dur)
                    .clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                let arc_w = (std::f32::consts::PI * t).sin();
                self.cursor_world = Some(Vec2::new(
                    from.x + (to.x - from.x) * eased + arc.x * arc_w,
                    from.y + (to.y - from.y) * eased + arc.y * arc_w,
                ));

                if t >= 1.0 {
                    if active.gesture.is_instant_after_approach() {
                        self.finish_step(&active, now);
                        self.start_next_step(now, speed_multiplier, viewport_center);
                    } else {
                        let scale = pacing_scale(self.queue.len() + 1, speed_multiplier);
                        let draw_ms = (active.gesture.base_draw_ms() * scale).clamp(30.0, 1200.0);
                        active.phase = StepPhase::Draw {
                            started_at: now,
                            duration: Duration::from_millis(draw_ms.round() as u64),
                            progress: 0.0,
                        };
                        self.cursor_world = Some(active.gesture.start_point());
                        self.active_step = Some(active);
                    }
                } else {
                    self.active_step = Some(active);
                }
            }
            StepPhase::Draw {
                started_at,
                duration,
                ..
            } => {
                let dur = duration.as_secs_f32().max(0.001);
                let raw_t = (now.saturating_duration_since(started_at).as_secs_f32() / dur)
                    .clamp(0.0, 1.0);
                // Smoothstep ease-in-out for natural pen strokes.
                let progress = raw_t * raw_t * (3.0 - 2.0 * raw_t);

                match &active.gesture {
                    DrawGesture::PathTrace {
                        polylines,
                        total_len,
                        ..
                    } => {
                        if let Some(pos) = sample_polylines_at_dist(polylines, progress * total_len)
                        {
                            self.cursor_world = Some(pos);
                        }
                    }
                    DrawGesture::FlowTrace {
                        polyline,
                        total_len,
                        ..
                    } => {
                        if let Some(pos) =
                            sample_polyline_at_dist(polyline, progress * total_len)
                        {
                            self.cursor_world = Some(pos);
                        }
                    }
                    DrawGesture::BoxDraft { bounds } => {
                        let eased = 1.0 - (1.0 - raw_t).powi(3);
                        self.cursor_world = Some(Vec2::new(
                            bounds.min.x + (bounds.max.x - bounds.min.x) * eased,
                            bounds.min.y + (bounds.max.y - bounds.min.y) * eased,
                        ));
                    }
                    DrawGesture::PointFocus { target } => {
                        self.cursor_world = Some(*target);
                    }
                }

                if raw_t >= 1.0 {
                    self.finish_step(&active, now);
                    self.start_next_step(now, speed_multiplier, viewport_center);
                } else {
                    active.phase = StepPhase::Draw {
                        started_at,
                        duration,
                        progress,
                    };
                    self.active_step = Some(active);
                }
            }
        }
    }

    fn finish_step(&mut self, active: &ActiveAgentStep, now: Instant) {
        self.cursor_world = Some(active.gesture.end_point());
        if let Some(id) = active.object_id {
            self.pending_reveal.remove(&id);
        }
        if let Some(bounds) = active.highlight_bounds {
            self.arrival_pulses.push(ArrivalPulse {
                bounds,
                started_at: now,
            });
        }
        self.last_activity_at = now;
    }

    fn flush(&mut self) {
        if let Some(last) = self.queue.back() {
            self.cursor_world = Some(last.gesture.end_point());
        } else if let Some(active) = &self.active_step {
            self.cursor_world = Some(active.gesture.end_point());
        }
        self.queue.clear();
        self.active_step = None;
        self.pending_reveal.clear();
    }
}

pub(crate) struct LiveBridgeState {
    instance_id: String,
    addr: String,
    token: String,
    started_at_ms: u64,
    manifest_path: Option<PathBuf>,
    last_manifest_signature: Option<(Option<String>, String)>,
    shutdown: Arc<AtomicBool>,
    inbound_rx: Option<async_mpsc::UnboundedReceiver<LiveInbound>>,

    // Multi-agent presence & choreography
    agents: BTreeMap<String, AgentTrack>,
    agent_order: Vec<String>,
    pub(crate) pending_reveal: HashSet<ObjectId>,
    pub(crate) speed_multiplier: f32,
    pub(crate) followed_agent: Option<String>,
    anim_pump_active: bool,
    anim_pump_gen: u64,
    last_tick_at: Instant,
    last_viewport_center: Vec2,
    checkpoints: BTreeMap<String, Vec<u8>>,
}

impl LiveBridgeState {
    pub(crate) fn new() -> Self {
        let now = Instant::now();
        let pid = std::process::id();
        let token = generate_live_token();
        let instance_id = format!("duckx-{pid}-{}", &token[..8]);
        let started_at_ms = now_epoch_ms();
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = async_mpsc::unbounded::<LiveInbound>();

        let mut addr = String::new();
        let mut manifest_path = None;
        let mut inbound_rx = None;

        match TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => {
                if let Ok(local_addr) = listener.local_addr() {
                    addr = local_addr.to_string();
                    let _ = listener.set_nonblocking(true);
                    let info = LiveInstanceInfo {
                        version: LIVE_PROTOCOL_VERSION,
                        instance_id: instance_id.clone(),
                        pid,
                        addr: addr.clone(),
                        token: token.clone(),
                        file_path: None,
                        title: "Duckx Canvas".to_string(),
                        started_at_ms,
                    };
                    match write_instance_manifest(&info) {
                        Ok(path) => {
                            manifest_path = Some(path);
                        }
                        Err(err) => {
                            log::warn!("Live AI bridge manifest write failed: {err}");
                        }
                    }
                    let token_for_thread = token.clone();
                    let shutdown_for_thread = Arc::clone(&shutdown);
                    std::thread::Builder::new()
                        .name("duckx-live-bridge".to_string())
                        .spawn(move || {
                            run_accept_loop(listener, token_for_thread, shutdown_for_thread, tx);
                        })
                        .ok();
                    inbound_rx = Some(rx);
                }
            }
            Err(err) => {
                log::warn!("Live AI bridge failed to bind loopback TCP listener: {err}");
            }
        }

        Self {
            instance_id,
            addr,
            token,
            started_at_ms,
            manifest_path,
            last_manifest_signature: None,
            shutdown,
            inbound_rx,
            agents: BTreeMap::new(),
            agent_order: Vec::new(),
            pending_reveal: HashSet::new(),
            speed_multiplier: 1.0,
            followed_agent: None,
            anim_pump_active: false,
            anim_pump_gen: 0,
            last_tick_at: now,
            last_viewport_center: Vec2::ZERO,
            checkpoints: BTreeMap::new(),
        }
    }

    #[cfg(test)]
    fn new_offline() -> Self {
        let now = Instant::now();
        Self {
            instance_id: "test-inst".to_string(),
            addr: String::new(),
            token: "test-token".to_string(),
            started_at_ms: 0,
            manifest_path: None,
            last_manifest_signature: None,
            shutdown: Arc::new(AtomicBool::new(false)),
            inbound_rx: None,
            agents: BTreeMap::new(),
            agent_order: Vec::new(),
            pending_reveal: HashSet::new(),
            speed_multiplier: 1.0,
            followed_agent: None,
            anim_pump_active: false,
            anim_pump_gen: 0,
            last_tick_at: now,
            last_viewport_center: Vec2::ZERO,
            checkpoints: BTreeMap::new(),
        }
    }

    pub(crate) fn sync_manifest(&mut self, file_path: Option<String>, title: String) {
        if self.addr.is_empty() {
            return;
        }
        let sig = (file_path.clone(), title.clone());
        if self.last_manifest_signature.as_ref() == Some(&sig) {
            return;
        }
        let info = LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: self.instance_id.clone(),
            pid: std::process::id(),
            addr: self.addr.clone(),
            token: self.token.clone(),
            file_path,
            title,
            started_at_ms: self.started_at_ms,
        };
        if let Ok(path) = write_instance_manifest(&info) {
            self.manifest_path = Some(path);
            self.last_manifest_signature = Some(sig);
        }
    }

    fn ensure_agent_mut(&mut self, raw_name: Option<String>, now: Instant) -> &mut AgentTrack {
        let name = raw_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "AI".to_string());
        if !self.agents.contains_key(&name) {
            let slot = self.agent_order.len();
            self.agent_order.push(name.clone());
            self.agents
                .insert(name.clone(), AgentTrack::new(name.clone(), slot, now));
        }
        self.agents.get_mut(&name).expect("agent inserted")
    }

    fn rebuild_pending_reveal(&mut self) {
        self.pending_reveal.clear();
        for track in self.agents.values() {
            self.pending_reveal.extend(track.pending_reveal.iter().copied());
        }
    }

    pub(crate) fn pending_count(&self) -> usize {
        self.agents.values().map(AgentTrack::pending_count).sum()
    }

    pub(crate) fn is_visible(&self, now: Instant) -> bool {
        self.agents.values().any(|t| t.is_visible(now))
    }

    pub(crate) fn needs_animation_tick(&self, now: Instant) -> bool {
        self.agents.values().any(|t| t.needs_animation(now))
            || self.followed_agent.is_some()
    }

    pub(crate) fn followed_cursor(&self) -> Option<Vec2> {
        let name = self.followed_agent.as_deref()?;
        self.agents.get(name)?.cursor_world
    }

    pub(crate) fn flush_playback(&mut self) {
        for track in self.agents.values_mut() {
            track.flush();
        }
        self.pending_reveal.clear();
    }

    pub(crate) fn clear_document_state(&mut self) {
        self.flush_playback();
        for track in self.agents.values_mut() {
            track.arrival_pulses.clear();
            track.cursor_world = None;
        }
        self.followed_agent = None;
        self.anim_pump_gen = self.anim_pump_gen.wrapping_add(1);
        self.anim_pump_active = false;
        self.checkpoints.clear();
    }

    pub(crate) fn disengage_follow(&mut self) {
        self.followed_agent = None;
    }

    fn enqueue_steps(
        &mut self,
        agent_name: Option<String>,
        color: Option<Color>,
        steps: Vec<QueuedCursorStep>,
        batch_label: Option<String>,
        viewport_center: Vec2,
        now: Instant,
    ) {
        self.last_viewport_center = viewport_center;
        let speed = self.speed_multiplier;
        let track = self.ensure_agent_mut(agent_name, now);
        if let Some(c) = color {
            track.custom_color = Some(c);
        }
        if let Some(label) = batch_label.filter(|s| !s.trim().is_empty()) {
            track.status_text = Some(label);
        }
        track.last_activity_at = now;
        track.dismissed = false;

        for step in steps {
            if step.is_created
                && let Some(id) = step.object_id
            {
                track.pending_reveal.insert(id);
            }
            track.queue.push_back(step);
        }
        if track.active_step.is_none() {
            track.start_next_step(now, speed, viewport_center);
        }
        self.rebuild_pending_reveal();
    }

    /// Advances all concurrent agents' cursor choreography and prunes finished pulses.
    pub(crate) fn tick_animation(&mut self, now: Instant) -> (f32, bool) {
        let dt = now
            .saturating_duration_since(self.last_tick_at)
            .as_secs_f32()
            .clamp(0.0, 0.1);
        self.last_tick_at = now;

        let speed = self.speed_multiplier;
        let center = self.last_viewport_center;
        for track in self.agents.values_mut() {
            track.tick(now, speed, center);
        }
        self.rebuild_pending_reveal();

        (dt, self.needs_animation_tick(now))
    }
}

impl Drop for LiveBridgeState {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(path) = self.manifest_path.take() {
            remove_instance_manifest(&path);
        }
    }
}

fn pacing_scale(queue_len: usize, speed_multiplier: f32) -> f32 {
    let base = if queue_len <= 3 {
        1.0
    } else if queue_len <= 12 {
        0.60
    } else if queue_len <= 25 {
        0.35
    } else {
        0.18
    };
    base / speed_multiplier.max(0.25)
}

fn agent_accent_color(slot: usize, theme: &Theme) -> Color {
    match slot % 6 {
        0 => theme.accent,
        1 => Color::rgb8(56, 189, 248),  // Sky Blue
        2 => Color::rgb8(244, 107, 163), // Rose Pink
        3 => Color::rgb8(52, 211, 153),  // Emerald
        4 => Color::rgb8(250, 191, 36),  // Amber
        _ => Color::rgb8(168, 140, 250), // Violet
    }
}

fn parse_agent_color(raw: &str) -> Option<Color> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let named = match trimmed.to_ascii_lowercase().as_str() {
        "blue" | "sky" => Some(Color::rgb8(56, 189, 248)),
        "pink" | "rose" => Some(Color::rgb8(244, 107, 163)),
        "green" | "emerald" => Some(Color::rgb8(52, 211, 153)),
        "amber" | "yellow" => Some(Color::rgb8(250, 191, 36)),
        "violet" | "purple" => Some(Color::rgb8(168, 140, 250)),
        "red" | "coral" => Some(Color::rgb8(248, 113, 113)),
        "orange" => Some(Color::rgb8(251, 146, 60)),
        "teal" | "cyan" => Some(Color::rgb8(45, 212, 191)),
        "indigo" => Some(Color::rgb8(129, 140, 248)),
        _ => None,
    };
    if let Some(c) = named {
        return Some(c);
    }
    let candidate = if trimmed.starts_with('#') {
        trimmed.to_string()
    } else {
        format!("#{trimmed}")
    };
    Color::from_hex(&candidate)
        .ok()
        .map(|c| c.with_alpha(1.0))
}

fn resolve_agent_color(track: &AgentTrack, theme: &Theme) -> Color {
    track
        .custom_color
        .unwrap_or_else(|| agent_accent_color(track.color_slot, theme))
}

fn cursor_border_color(theme: &Theme) -> Color {
    match theme.appearance {
        Appearance::Light => Color::rgb8(255, 255, 255),
        Appearance::Dark => Color::rgb8(0, 0, 0),
    }
}

fn cursor_badge_text_color(fill: Color) -> Color {
    let white = Color::rgb8(255, 255, 255);
    let dark = Color::rgb8(17, 24, 39);
    if Color::contrast_ratio(white, fill) >= Color::contrast_ratio(dark, fill) {
        white
    } else {
        dark
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CursorShadowKey(Vec<(u32, u32, u32, u32)>);

impl CursorShadowKey {
    fn from_shadows(shadows: &[BoxShadow]) -> Self {
        Self(
            shadows
                .iter()
                .map(|s| {
                    (
                        s.color.a.to_bits(),
                        f32::from(s.offset.x).to_bits(),
                        f32::from(s.offset.y).to_bits(),
                        f32::from(s.blur_radius).to_bits(),
                    )
                })
                .collect(),
        )
    }
}

struct CachedCursorShadow {
    key: CursorShadowKey,
    pad: u32,
    width: u32,
    height: u32,
    image: Arc<RenderImage>,
}

fn pointer2_filled_alpha() -> Option<&'static [f32]> {
    static ALPHA: OnceLock<Option<Vec<f32>>> = OnceLock::new();
    ALPHA
        .get_or_init(|| {
            let path = Icon::asset_path("pointer-2", IconVariant::Filled);
            let bytes = FilesystemAssets::discover().load(&path).ok()??;
            let tree = duckx_render::parse_svg_tree(&bytes).ok()?;
            let (w, h, bgra) = duckx_render::rasterize_svg_bgra(
                &tree,
                CURSOR_ICON_PX as f32,
                CURSOR_ICON_PX as f32,
                0.0,
                Some([0, 0, 0, 255]),
                128,
            )?;
            if w != CURSOR_ICON_PX || h != CURSOR_ICON_PX {
                return None;
            }
            Some(
                bgra.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|px| px[3] as f32 / 255.0)
                    .collect(),
            )
        })
        .as_deref()
}

fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil() as usize;
    let mut weights = Vec::with_capacity(radius * 2 + 1);
    let inv_two_sigma_sq = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0f32;
    for i in -(radius as isize)..=(radius as isize) {
        let x = i as f32;
        let w = (-x * x * inv_two_sigma_sq).exp();
        weights.push(w);
        sum += w;
    }
    if sum > 0.0 {
        for w in &mut weights {
            *w /= sum;
        }
    }
    weights
}

fn blur_alpha_separable(src: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.25 || width == 0 || height == 0 {
        return src.to_vec();
    }
    let kernel = gaussian_kernel(sigma);
    let radius = kernel.len() / 2;
    let mut horiz = vec![0.0f32; width * height];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut acc = 0.0f32;
            for (k_idx, &weight) in kernel.iter().enumerate() {
                let sx = x as isize + k_idx as isize - radius as isize;
                if sx >= 0 && sx < width as isize {
                    acc += src[row + sx as usize] * weight;
                }
            }
            horiz[row + x] = acc;
        }
    }
    let mut out = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut acc = 0.0f32;
            for (k_idx, &weight) in kernel.iter().enumerate() {
                let sy = y as isize + k_idx as isize - radius as isize;
                if sy >= 0 && sy < height as isize {
                    acc += horiz[sy as usize * width + x] * weight;
                }
            }
            out[y * width + x] = acc;
        }
    }
    out
}

fn compose_cursor_shadow_bgra(
    icon_alpha: &[f32],
    icon_size: u32,
    shadows: &[BoxShadow],
) -> Option<(u32, u32, u32, Vec<u8>)> {
    if shadows.is_empty() || icon_size == 0 {
        return None;
    }
    let expected_len = (icon_size as usize).checked_mul(icon_size as usize)?;
    if icon_alpha.len() != expected_len {
        return None;
    }

    let pad = shadows
        .iter()
        .map(|s| {
            let ox = f32::from(s.offset.x).abs();
            let oy = f32::from(s.offset.y).abs();
            let blur = f32::from(s.blur_radius).clamp(0.0, 64.0);
            (ox.max(oy) + (blur * 0.5 * 3.0).ceil()).ceil() as u32
        })
        .max()
        .unwrap_or(0)
        .clamp(4, 96);

    let width = icon_size + 2 * pad;
    let height = icon_size + 2 * pad;
    let wu = width as usize;
    let hu = height as usize;
    let mut out_alpha = vec![0.0f32; wu * hu];
    let mut scratch = vec![0.0f32; wu * hu];

    for shadow in shadows {
        let layer_alpha = shadow.color.a.clamp(0.0, 1.0);
        if layer_alpha <= 0.0 {
            continue;
        }
        scratch.fill(0.0);
        let dx = pad as i32 + f32::from(shadow.offset.x).round() as i32;
        let dy = pad as i32 + f32::from(shadow.offset.y).round() as i32;
        for sy in 0..icon_size as i32 {
            let ty = sy + dy;
            if ty < 0 || ty >= height as i32 {
                continue;
            }
            for sx in 0..icon_size as i32 {
                let tx = sx + dx;
                if tx < 0 || tx >= width as i32 {
                    continue;
                }
                let src_a = icon_alpha[sy as usize * icon_size as usize + sx as usize];
                if src_a > 0.0 {
                    scratch[ty as usize * wu + tx as usize] = src_a;
                }
            }
        }
        let sigma = f32::from(shadow.blur_radius).clamp(0.0, 64.0) * 0.5;
        let blurred = blur_alpha_separable(&scratch, wu, hu, sigma);
        for (dst, &b) in out_alpha.iter_mut().zip(blurred.iter()) {
            let src_a = (b * layer_alpha).clamp(0.0, 1.0);
            *dst = src_a + *dst * (1.0 - src_a);
        }
    }

    let mut bgra = vec![0u8; wu * hu * 4];
    for (i, &a) in out_alpha.iter().enumerate() {
        bgra[i * 4 + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    Some((pad, width, height, bgra))
}

fn cursor_shadow_cache() -> &'static Mutex<Vec<CachedCursorShadow>> {
    static CACHE: OnceLock<Mutex<Vec<CachedCursorShadow>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn cached_cursor_shadow_image(
    shadows: &[BoxShadow],
    window: &mut Window,
) -> Option<(u32, u32, u32, Arc<RenderImage>)> {
    if shadows.is_empty() {
        return None;
    }
    let key = CursorShadowKey::from_shadows(shadows);
    {
        let mut cache = cursor_shadow_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pos) = cache.iter().position(|entry| entry.key == key) {
            let entry = cache.remove(pos);
            let out = (entry.pad, entry.width, entry.height, Arc::clone(&entry.image));
            cache.push(entry);
            return Some(out);
        }
    }

    let icon_alpha = pointer2_filled_alpha()?;
    let (pad, width, height, bgra) =
        compose_cursor_shadow_bgra(icon_alpha, CURSOR_ICON_PX, shadows)?;
    let buffer = ImageBuffer::<ImgRgba<u8>, _>::from_raw(width, height, bgra)?;
    let image = Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )));

    let mut cache = cursor_shadow_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.len() >= CURSOR_SHADOW_CACHE_LIMIT {
        let oldest = cache.remove(0);
        let _ = window.drop_image(oldest.image);
    }
    cache.push(CachedCursorShadow {
        key,
        pad,
        width,
        height,
        image: Arc::clone(&image),
    });
    Some((pad, width, height, image))
}

fn eval_cubic_bez(p0: Vec2, c1: Vec2, c2: Vec2, p1: Vec2, t: f32) -> Vec2 {
    let inv = 1.0 - t;
    let b0 = inv * inv * inv;
    let b1 = 3.0 * inv * inv * t;
    let b2 = 3.0 * inv * t * t;
    let b3 = t * t * t;
    Vec2::new(
        b0 * p0.x + b1 * c1.x + b2 * c2.x + b3 * p1.x,
        b0 * p0.y + b1 * c1.y + b2 * c2.y + b3 * p1.y,
    )
}

fn polyline_length(pts: &[Vec2]) -> f32 {
    pts.windows(2)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum()
}

fn sample_polyline_at_dist(pts: &[Vec2], target_dist: f32) -> Option<Vec2> {
    if pts.is_empty() {
        return None;
    }
    if target_dist <= 0.0 || pts.len() == 1 {
        return Some(pts[0]);
    }
    let mut acc = 0.0f32;
    for w in pts.windows(2) {
        let seg = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
        if acc + seg >= target_dist && seg > 1e-4 {
            let t = (target_dist - acc) / seg;
            return Some(Vec2::new(
                w[0].x + (w[1].x - w[0].x) * t,
                w[0].y + (w[1].y - w[0].y) * t,
            ));
        }
        acc += seg;
    }
    pts.last().copied()
}

fn sample_polylines_at_dist(polylines: &[Vec<Vec2>], target_dist: f32) -> Option<Vec2> {
    let mut rem = target_dist.max(0.0);
    for poly in polylines {
        let len = polyline_length(poly);
        if rem <= len {
            return sample_polyline_at_dist(poly, rem);
        }
        rem -= len;
    }
    polylines.iter().rev().find_map(|p| p.last().copied())
}

fn partial_polyline(pts: &[Vec2], max_dist: f32) -> Vec<Vec2> {
    if pts.is_empty() || max_dist <= 0.0 {
        return Vec::new();
    }
    let mut out = vec![pts[0]];
    let mut acc = 0.0f32;
    for w in pts.windows(2) {
        let seg = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
        if acc + seg >= max_dist && seg > 1e-4 {
            let t = (max_dist - acc) / seg;
            out.push(Vec2::new(
                w[0].x + (w[1].x - w[0].x) * t,
                w[0].y + (w[1].y - w[0].y) * t,
            ));
            break;
        }
        out.push(w[1]);
        acc += seg;
    }
    out
}

fn extract_draw_gesture(
    doc: &Document,
    object_id: Option<ObjectId>,
    step: &DerivedCursorStep,
) -> DrawGesture {
    if !step.is_created {
        return DrawGesture::PointFocus {
            target: step.target_world,
        };
    }
    let Some(id) = object_id else {
        return DrawGesture::PointFocus {
            target: step.target_world,
        };
    };
    let Some(obj) = doc.object(id) else {
        return DrawGesture::PointFocus {
            target: step.target_world,
        };
    };
    let Some(payload) = doc.object_payload_ref(id) else {
        return DrawGesture::PointFocus {
            target: step.target_world,
        };
    };

    match payload {
        Payload::Path(vp) => {
            let transform = obj.transform();
            let size = vp.size();
            let map = |p: Vec2| transform.map_point(p, size);
            let mut polylines = Vec::new();
            let mut total_len = 0.0f32;
            for c in 0..vp.contour_count() {
                let pts = vp.contour_points(c);
                if pts.is_empty() {
                    continue;
                }
                let closed = vp.contour_closed(c);
                let mut sampled = Vec::new();
                let seg_count = if closed { pts.len() } else { pts.len() - 1 };
                for i in 0..seg_count {
                    let a = pts[i];
                    let b = pts[(i + 1) % pts.len()];
                    let p0 = map(a.anchor);
                    let c1 = map(Vec2::new(
                        a.anchor.x + a.handle_out.map_or(0.0, |h| h.x),
                        a.anchor.y + a.handle_out.map_or(0.0, |h| h.y),
                    ));
                    let c2 = map(Vec2::new(
                        b.anchor.x + b.handle_in.map_or(0.0, |h| h.x),
                        b.anchor.y + b.handle_in.map_or(0.0, |h| h.y),
                    ));
                    let p1 = map(b.anchor);
                    let start_s = if i == 0 { 0 } else { 1 };
                    for s in start_s..=BEZIER_SUBDIVISIONS {
                        let t = s as f32 / BEZIER_SUBDIVISIONS as f32;
                        sampled.push(eval_cubic_bez(p0, c1, c2, p1, t));
                    }
                }
                let len = polyline_length(&sampled);
                if len > 1.0 {
                    total_len += len;
                    polylines.push(sampled);
                }
            }
            if !polylines.is_empty() {
                let stroke_color = if vp.stroke.is_visible() {
                    Some(vp.stroke.representative_rgba())
                } else {
                    vp.fill.as_ref().map(duckx_core::Paint::representative_rgba)
                };
                return DrawGesture::PathTrace {
                    polylines,
                    total_len,
                    stroke_color,
                    stroke_width: vp.stroke_width.max(2.5),
                };
            }
        }
        Payload::Flow(flow) => {
            if let Some(geom) = doc.resolve_flow(id) {
                let [p0, c1, c2, p1] = geom.control_points();
                let mut polyline = Vec::with_capacity(FLOW_SUBDIVISIONS + 1);
                for s in 0..=FLOW_SUBDIVISIONS {
                    let t = s as f32 / FLOW_SUBDIVISIONS as f32;
                    polyline.push(eval_cubic_bez(p0, c1, c2, p1, t));
                }
                let total_len = polyline_length(&polyline);
                if total_len > 1.0 {
                    return DrawGesture::FlowTrace {
                        polyline,
                        total_len,
                        stroke_color: (flow.stroke.a > 0.01).then_some(flow.stroke),
                        stroke_width: flow.stroke_width.max(2.5),
                    };
                }
            }
        }
        Payload::Line(line) => {
            let transform = obj.transform();
            let size = line.size();
            let p0 = transform.map_point(line.from, size);
            let p1 = transform.map_point(line.to, size);
            let polyline = vec![p0, p1];
            let total_len = polyline_length(&polyline);
            if total_len > 1.0 {
                return DrawGesture::FlowTrace {
                    polyline,
                    total_len,
                    stroke_color: (line.stroke.a > 0.01).then_some(line.stroke),
                    stroke_width: line.stroke_width.max(2.5),
                };
            }
        }
        _ => {}
    }

    if let Some(bounds) = step.highlight_bounds
        && (bounds.width() > 2.0 || bounds.height() > 2.0)
    {
        DrawGesture::BoxDraft { bounds }
    } else {
        DrawGesture::PointFocus {
            target: step.target_world,
        }
    }
}

fn run_accept_loop(
    listener: TcpListener,
    token: String,
    shutdown: Arc<AtomicBool>,
    tx: async_mpsc::UnboundedSender<LiveInbound>,
) {
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                let token_clone = token.clone();
                let tx_clone = tx.clone();
                let shutdown_clone = Arc::clone(&shutdown);
                let _ = std::thread::Builder::new()
                    .name("duckx-live-conn".to_string())
                    .spawn(move || {
                        handle_connection(stream, token_clone, shutdown_clone, tx_clone);
                    });
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }
}

fn handle_connection(
    stream: TcpStream,
    expected_token: String,
    shutdown: Arc<AtomicBool>,
    tx: async_mpsc::UnboundedSender<LiveInbound>,
) {
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut writer = stream;
    let mut line = String::new();

    while !shutdown.load(Ordering::Relaxed) {
        line.clear();
        let Ok(n) = reader.read_line(&mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        if line.len() > LIVE_MAX_LINE_BYTES {
            let resp = LiveResponse::err("too_large", "Live bridge request exceeded max line size");
            let _ = write_response(&mut writer, &resp);
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<LiveWireRequest>(trimmed) {
            Err(err) => LiveResponse::err("parse", format!("Invalid live request: {err}")),
            Ok(wire) if wire.token != expected_token => {
                LiveResponse::err("unauthorized", "Invalid live bridge session token")
            }
            Ok(wire) => {
                let (reply_tx, reply_rx) = mpsc::sync_channel::<LiveResponse>(1);
                let inbound = LiveInbound {
                    request: wire.request,
                    reply: reply_tx,
                };
                if tx.unbounded_send(inbound).is_err() {
                    LiveResponse::err("closed", "Duckx desktop window closed")
                } else {
                    match reply_rx.recv_timeout(REPLY_TIMEOUT) {
                        Ok(r) => r,
                        Err(_) => LiveResponse::err("timeout", "Desktop UI thread timed out"),
                    }
                }
            }
        };
        if write_response(&mut writer, &resp).is_err() {
            break;
        }
    }
}

fn write_response(writer: &mut TcpStream, resp: &LiveResponse) -> std::io::Result<()> {
    let json = serde_json::to_string(resp)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    writer.write_all(json.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn aabb_array(a: Aabb) -> [f32; 4] {
    [a.min.x, a.min.y, a.max.x, a.max.y]
}

fn rect_from_xywh(r: [f32; 4]) -> Aabb {
    Aabb {
        min: Vec2::new(r[0], r[1]),
        max: Vec2::new(r[0] + r[2].max(0.0), r[1] + r[3].max(0.0)),
    }
}

fn rgba_to_ui(r: Rgba) -> Color {
    super::ui_color(r)
}

enum LiveHandleResult {
    Ready(LiveResponse),
    Background(Box<dyn FnOnce() -> LiveResponse + Send + 'static>),
}

impl Editor {
    /// Starts the async GPUI receiver draining incoming loopback live-bridge requests.
    pub(crate) fn start_live_bridge(&mut self, cx: &mut Context<Self>) {
        let Some(mut rx) = self.live_bridge.inbound_rx.take() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            while let Some(inbound) = rx.next().await {
                let outcome =
                    this.update(cx, |this, cx| this.handle_live_request_async(inbound.request, cx));
                match outcome {
                    Ok(LiveHandleResult::Ready(resp)) => {
                        let _ = inbound.reply.send(resp);
                    }
                    Ok(LiveHandleResult::Background(work)) => {
                        let reply = inbound.reply;
                        cx.background_executor()
                            .spawn(async move {
                                let resp = work();
                                let _ = reply.send(resp);
                            })
                            .detach();
                    }
                    Err(_) => {
                        let _ = inbound.reply.send(LiveResponse::err(
                            "closed",
                            "Duckx desktop window is no longer active",
                        ));
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn sync_live_bridge_manifest(&mut self, title: &str) {
        let file_path = self.doc_io.path.as_ref().map(|p| p.display().to_string());
        self.live_bridge.sync_manifest(file_path, title.to_string());
    }

    fn current_viewport_center(&self) -> Vec2 {
        let viewport = self.session.context().viewport();
        let screen = viewport.screen_size();
        viewport.screen_to_world(Vec2::new(screen.x * 0.5, screen.y * 0.5))
    }

    fn ensure_live_anim_pump(&mut self, cx: &mut Context<Self>) {
        if self.live_bridge.anim_pump_active {
            return;
        }
        self.live_bridge.anim_pump_active = true;
        self.live_bridge.anim_pump_gen = self.live_bridge.anim_pump_gen.wrapping_add(1);
        let pump_gen = self.live_bridge.anim_pump_gen;
        self.live_bridge.last_tick_at = Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(ANIM_FRAME_INTERVAL).await;
                let keep_going = this.update(cx, |this, cx| {
                    if this.live_bridge.anim_pump_gen != pump_gen {
                        return false;
                    }
                    let now = Instant::now();
                    let (dt, needs_more) = this.live_bridge.tick_animation(now);
                    this.apply_live_follow_camera(dt, cx.reduce_motion());
                    cx.notify();
                    if !needs_more {
                        this.live_bridge.anim_pump_active = false;
                    }
                    needs_more
                });
                match keep_going {
                    Ok(true) => continue,
                    _ => break,
                }
            }
        })
        .detach();
    }

    pub(crate) fn apply_live_follow_camera(&mut self, dt: f32, reduced_motion: bool) {
        let Some(target) = self.live_bridge.followed_cursor() else {
            return;
        };
        if dt <= 0.0 {
            return;
        }
        let smooth_time = if reduced_motion
            || self.themes.motion_preference == gpui_duckx::MotionPreference::Reduced
        {
            0.0
        } else {
            super::camera_motion::smoothness_to_smooth_time(self.themes.camera_smoothness)
        };
        let current_center = self.current_viewport_center();
        let next_center =
            self.camera_motion
                .step_follow_pan(current_center, target, smooth_time, dt);
        self.session
            .context_mut()
            .viewport_mut()
            .set_pan(next_center);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn exec_live_commands(
        &mut self,
        commands: Vec<duckx_core::Command>,
        atomic: bool,
        label: Option<String>,
        agent_name: Option<String>,
        color: Option<String>,
        instant: bool,
        strict: bool,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, (&'static str, String)> {
        let has_plain_paste = commands.iter().any(|cmd| {
            matches!(
                cmd,
                duckx_core::Command::Paste {
                    from_path: None,
                    bundle_base64: None,
                    ..
                }
            )
        });
        let has_copy_or_cut = commands.iter().any(|cmd| {
            matches!(
                cmd,
                duckx_core::Command::CopyByKeys { .. } | duckx_core::Command::CutByKeys { .. }
            )
        });
        if has_plain_paste
            && let crate::clipboard::ClipboardPasteAction::Bundle { bundle, .. } =
                crate::clipboard::read_clipboard_action(cx)
        {
            self.session.set_clipboard(Some(bundle));
        }
        let policy = FsPolicy::Unrestricted;
        let tx_label = label.clone().or_else(|| Some("AI Live".to_string()));
        let before = duckx_core::CanvasSnapshot::capture(self.session.document());
        let epoch_before = self.session.epoch();
        let effective_atomic = atomic || strict;
        let results = if effective_atomic {
            self.session
                .dispatch_batch_atomic_with_policy_and_aliases(
                    commands.clone(),
                    tx_label,
                    &policy,
                )
        } else {
            self.session
                .dispatch_batch_with_policy_and_aliases(commands.clone(), &policy)
        };
        let (results, aliases) = results.map_err(|e| ("exec", e))?;

        if has_copy_or_cut && let Some(bundle) = self.session.clipboard().cloned() {
            let _ = crate::clipboard::write_objects_to_clipboard(bundle, cx);
        }

        let lint_report = lint_document(self.session.document(), &LintOptions::default());
        let critique = lint_report.critique_text();
        if strict && let Some(crit) = critique {
            if self.session.epoch() != epoch_before {
                let _ = self.session.undo();
            }
            cx.notify();
            return Err(("lint", crit));
        }

        let mut created_bounds = serde_json::Map::new();
        for res in &results {
            match res {
                CommandResult::ObjectCreated { key } => {
                    if let Some(id) = self.session.document().object_by_key(key)
                        && let Some(a) = self
                            .session
                            .document()
                            .object_tight_aabb(id)
                            .or_else(|| self.session.document().world_aabb(id))
                    {
                        created_bounds.insert(key.clone(), json!(aabb_array(a)));
                    }
                }
                CommandResult::ObjectsCreated { keys } => {
                    for key in keys {
                        if let Some(id) = self.session.document().object_by_key(key)
                            && let Some(a) = self
                                .session
                                .document()
                                .object_tight_aabb(id)
                                .or_else(|| self.session.document().world_aabb(id))
                        {
                            created_bounds.insert(key.clone(), json!(aabb_array(a)));
                        }
                    }
                }
                _ => {}
            }
        }

        let derived = extract_derived_cursor_steps(self.session.document(), &commands, &results);
        let queued_count = derived.len();
        let now = Instant::now();
        let parsed_color = color.as_deref().and_then(parse_agent_color);
        if instant {
            let track = self.live_bridge.ensure_agent_mut(agent_name, now);
            if let Some(c) = parsed_color {
                track.custom_color = Some(c);
            }
            if let Some(last) = derived.last() {
                track.cursor_world = Some(last.target_world);
            }
            track.last_activity_at = now;
            track.dismissed = false;
        } else if !derived.is_empty() {
            let viewport_center = self.current_viewport_center();
            let steps: Vec<QueuedCursorStep> = derived
                .into_iter()
                .map(|d: DerivedCursorStep| {
                    let object_id = d
                        .object_key
                        .as_deref()
                        .and_then(|k| self.session.document().object_by_key(k));
                    let gesture = extract_draw_gesture(self.session.document(), object_id, &d);
                    QueuedCursorStep {
                        highlight_bounds: d.highlight_bounds,
                        object_id,
                        is_created: d.is_created,
                        action_label: d.action_label,
                        batch_label: label.clone(),
                        gesture,
                    }
                })
                .collect();
            self.live_bridge.enqueue_steps(
                agent_name,
                parsed_color,
                steps,
                label,
                viewport_center,
                now,
            );
            self.ensure_live_anim_pump(cx);
        }

        let obs_opts = duckx_core::ObserveOptions {
            viewport: Some(self.session.context().viewport().world_bounds()),
            ..Default::default()
        };
        let observation = duckx_core::observe_delta_text(
            &before,
            self.session.document(),
            self.session.epoch(),
            &obs_opts,
        );

        self.sync_copy_files_after_document_mutation();
        self.reconcile_pip_windows(cx);
        cx.notify();

        let mut payload = json!({
            "ok": true,
            "results": results,
            "created_bounds": created_bounds,
            "queued_steps": queued_count,
            "epoch": self.session.epoch(),
            "dirty": self.session.is_dirty(),
            "file_path": self.doc_io.path.as_ref().map(|p| p.display().to_string()),
            "observation": observation,
        });
        if !aliases.is_empty() {
            payload["aliases"] =
                serde_json::Value::Object(duckx_core::batch_aliases_to_json(&aliases));
        }
        if let Some(crit) = critique {
            payload["critique"] = serde_json::Value::String(crit);
        }
        Ok(payload)
    }

    fn build_live_context(&self) -> LiveContextSnapshot {
        let viewport = self.session.context().viewport();
        let screen = viewport.screen_size();
        let center = viewport.screen_to_world(Vec2::new(screen.x * 0.5, screen.y * 0.5));
        let doc = self.session.document();
        let selection = self
            .session
            .selection()
            .iter()
            .filter_map(|id| {
                let obj = doc.object(id)?;
                let kind = doc
                    .object_payload_ref(id)
                    .map(duckx_core::payload_kind)
                    .unwrap_or("unknown");
                Some(LiveSelectionItem {
                    key: obj.key().to_string(),
                    name: obj.name().to_string(),
                    kind: kind.to_string(),
                    bounds: doc.world_aabb(id).map(aabb_array),
                })
            })
            .collect();
        let wb = viewport.world_bounds();
        let visible_object_count = doc.query_viewport(wb).len();
        LiveContextSnapshot {
            instance_id: self.live_bridge.instance_id.clone(),
            pid: std::process::id(),
            file_path: self.doc_io.path.as_ref().map(|p| p.display().to_string()),
            title: self.live_document_title(),
            epoch: self.session.epoch(),
            dirty: self.session.is_dirty(),
            object_count: doc.object_count(),
            visible_object_count,
            tool: self.session.context().tool().as_id().to_string(),
            mode: format!("{:?}", self.session.context().mode()),
            viewport: LiveViewportSnapshot {
                center: [center.x, center.y],
                zoom: viewport.zoom(),
                screen_size: [screen.x, screen.y],
                world_bounds: aabb_array(wb),
            },
            selection,
            playback_pending: self.live_bridge.pending_count(),
            following_ai: self.live_bridge.followed_agent.is_some(),
        }
    }

    fn live_document_title(&self) -> String {
        self.doc_io
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_string()
    }

    fn handle_live_request_async(
        &mut self,
        request: LiveRequest,
        cx: &mut Context<Self>,
    ) -> LiveHandleResult {
        match request {
            LiveRequest::RenderNode {
                sink,
                format,
                max_edge,
                include_preview,
            } => self.prepare_live_render_node(
                sink.as_deref(),
                format.as_deref(),
                max_edge,
                include_preview,
            ),
            LiveRequest::Export {
                ref_selector,
                frame,
                keys,
                format,
                scale,
                padding,
                background,
            } => self.prepare_live_export(
                ref_selector.as_deref(),
                frame.as_deref(),
                &keys,
                format.as_deref(),
                scale,
                padding,
                background,
            ),
            other => LiveHandleResult::Ready(self.handle_live_request(other, cx)),
        }
    }

    fn handle_live_request(
        &mut self,
        request: LiveRequest,
        cx: &mut Context<Self>,
    ) -> LiveResponse {
        match request {
            LiveRequest::Ping => {
                let ctx = self.build_live_context();
                LiveResponse::ok(json!({
                    "ok": true,
                    "version": LIVE_PROTOCOL_VERSION,
                    "instance_id": ctx.instance_id,
                    "pid": ctx.pid,
                    "file_path": ctx.file_path,
                    "title": ctx.title,
                    "epoch": ctx.epoch,
                    "dirty": ctx.dirty,
                    "playback_pending": ctx.playback_pending,
                }))
            }
            LiveRequest::Context => {
                let ctx = self.build_live_context();
                match serde_json::to_value(ctx) {
                    Ok(v) => LiveResponse::ok(v),
                    Err(e) => LiveResponse::err("serialize", e.to_string()),
                }
            }
            LiveRequest::Presence {
                agent_name,
                color,
                status,
                active,
            } => {
                let now = Instant::now();
                let parsed_color = color.as_deref().and_then(parse_agent_color);
                let track = self.live_bridge.ensure_agent_mut(agent_name, now);
                if let Some(c) = parsed_color {
                    track.custom_color = Some(c);
                }
                if active {
                    track.status_text = status;
                    track.last_activity_at = now;
                    track.dismissed = false;
                } else {
                    track.status_text = None;
                }
                cx.notify();
                LiveResponse::ok(json!({ "ok": true }))
            }
            LiveRequest::Flush => {
                self.live_bridge.flush_playback();
                cx.notify();
                LiveResponse::ok(json!({ "ok": true }))
            }
            LiveRequest::Tx { action, tag } => {
                let tag_name = tag
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("default");
                match action.as_str() {
                    "undo" => {
                        self.live_bridge.flush_playback();
                        let changed = self.session.undo();
                        self.sync_copy_files_after_document_mutation();
                        self.reconcile_pip_windows(cx);
                        cx.notify();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "action": "undo",
                            "changed": changed,
                            "epoch": self.session.epoch(),
                            "dirty": self.session.is_dirty(),
                        }))
                    }
                    "redo" => {
                        self.live_bridge.flush_playback();
                        let changed = self.session.redo();
                        self.sync_copy_files_after_document_mutation();
                        self.reconcile_pip_windows(cx);
                        cx.notify();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "action": "redo",
                            "changed": changed,
                            "epoch": self.session.epoch(),
                            "dirty": self.session.is_dirty(),
                        }))
                    }
                    "checkpoint" => {
                        let viewport = self.session.context().viewport();
                        let screen = viewport.screen_size();
                        let center =
                            viewport.screen_to_world(Vec2::new(screen.x * 0.5, screen.y * 0.5));
                        let opts = SaveOptions {
                            view: Some(duckx_core::SavedView {
                                pan: [center.x, center.y],
                                zoom: viewport.zoom(),
                            }),
                            selection: self.session.selection().iter().collect(),
                            app_name: Some("duckx-live-checkpoint".to_string()),
                            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
                        };
                        let bytes = match duckx_core::DuckxSaveSnapshot::capture(
                            self.session.document(),
                            opts,
                        )
                        .encode_bytes()
                        {
                            Ok(b) => b,
                            Err(e) => {
                                return LiveResponse::err(
                                    "checkpoint",
                                    format!("Checkpoint failed: {e}"),
                                );
                            }
                        };
                        let byte_len = bytes.len();
                        self.live_bridge
                            .checkpoints
                            .insert(tag_name.to_string(), bytes);
                        LiveResponse::ok(json!({
                            "ok": true,
                            "action": "checkpoint",
                            "tag": tag_name,
                            "bytes": byte_len,
                            "epoch": self.session.epoch(),
                            "dirty": self.session.is_dirty(),
                        }))
                    }
                    "rollback" => {
                        let Some(bytes) = self.live_bridge.checkpoints.get(tag_name).cloned()
                        else {
                            return LiveResponse::err(
                                "not_found",
                                format!("Unknown checkpoint tag `{tag_name}`"),
                            );
                        };
                        let loaded = match duckx_core::load_duckx_package(&bytes) {
                            Ok(l) => l,
                            Err(e) => {
                                return LiveResponse::err(
                                    "parse",
                                    format!("Corrupt checkpoint `{tag_name}`: {e}"),
                                );
                            }
                        };
                        self.live_bridge.flush_playback();
                        self.session.replace_document(loaded.document);
                        self.session.select_set(loaded.selection);
                        self.session.mark_dirty();
                        let obs_opts = duckx_core::ObserveOptions {
                            viewport: Some(self.session.context().viewport().world_bounds()),
                            ..Default::default()
                        };
                        let observation =
                            duckx_core::observe_document_text(self.session.document(), &obs_opts);
                        self.sync_copy_files_after_document_mutation();
                        self.reconcile_pip_windows(cx);
                        cx.notify();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "action": "rollback",
                            "tag": tag_name,
                            "objects": self.session.document().object_count(),
                            "epoch": self.session.epoch(),
                            "dirty": self.session.is_dirty(),
                            "observation": observation,
                        }))
                    }
                    "list_checkpoints" => {
                        let tags: Vec<String> =
                            self.live_bridge.checkpoints.keys().cloned().collect();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "action": "list_checkpoints",
                            "tags": tags,
                        }))
                    }
                    other => LiveResponse::err(
                        "usage",
                        format!(
                            "Unsupported live tx action `{other}` (expected undo, redo, checkpoint, rollback, list_checkpoints)"
                        ),
                    ),
                }
            }
            LiveRequest::Exec {
                commands,
                atomic,
                label,
                agent_name,
                color,
                instant,
                strict,
            } => match self.exec_live_commands(
                commands,
                atomic,
                label,
                agent_name,
                color,
                instant,
                strict,
                cx,
            ) {
                Ok(payload) => LiveResponse::ok(payload),
                Err((code, msg)) => LiveResponse::err(code, msg),
            },
            LiveRequest::Inspect {
                mode,
                ref_selector,
                tree,
                keys,
                kind,
                name,
                parent,
                in_rect,
                in_viewport,
                full,
                sockets,
                text,
                width,
                height,
            } => self.handle_live_inspect(
                &mode,
                ref_selector.as_deref(),
                tree,
                &keys,
                kind.as_deref(),
                name.as_deref(),
                parent.as_deref(),
                in_rect,
                in_viewport,
                full,
                sockets,
                text,
                width,
                height,
                cx,
            ),
            LiveRequest::Save { path } => {
                let target = path
                    .as_deref()
                    .map(PathBuf::from)
                    .or_else(|| self.doc_io.path.clone());
                let Some(target) = target else {
                    return LiveResponse::err(
                        "usage",
                        "No active file path on desktop window; pass `path`",
                    );
                };
                let viewport = self.session.context().viewport();
                let screen = viewport.screen_size();
                let center = viewport.screen_to_world(Vec2::new(screen.x * 0.5, screen.y * 0.5));
                let opts = SaveOptions {
                    view: Some(duckx_core::SavedView {
                        pan: [center.x, center.y],
                        zoom: viewport.zoom(),
                    }),
                    selection: self.session.selection().iter().collect(),
                    app_name: Some("Duckx Canvas".to_string()),
                    app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
                };
                match save_duckx_to_path(&target, self.session.document(), opts) {
                    Ok(()) => {
                        self.session.mark_saved();
                        self.doc_io.path = Some(target.clone());
                        let title = self.live_document_title();
                        self.sync_live_bridge_manifest(&title);
                        cx.notify();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "path": target.display().to_string(),
                            "epoch": self.session.epoch(),
                            "dirty": self.session.is_dirty(),
                        }))
                    }
                    Err(e) => LiveResponse::err("io", format!("Failed to save: {e}")),
                }
            }
            LiveRequest::Export { .. } | LiveRequest::RenderNode { .. } => {
                unreachable!("Export and RenderNode are dispatched via handle_live_request_async")
            }
        }
    }

    fn discover_live_fonts() -> Vec<duckx_render::RasterTextFont> {
        let mut font_dirs = vec![PathBuf::from("assets/fonts")];
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            font_dirs.push(dir.join("assets").join("fonts"));
            font_dirs.push(dir.join("..").join("assets").join("fonts"));
            font_dirs.push(dir.join("..").join("..").join("assets").join("fonts"));
        }
        let mut extra_fonts = Vec::new();
        for dir in font_dirs {
            if dir.is_dir() {
                extra_fonts.extend(duckx_render::discover_bundled_fonts_in(&dir));
            }
        }
        extra_fonts
    }

    fn prepare_live_render_node(
        &self,
        sink: Option<&str>,
        format: Option<&str>,
        max_edge: Option<u32>,
        include_preview: bool,
    ) -> LiveHandleResult {
        let doc = self.session.document();
        let sink_id = if let Some(sel) = sink.map(str::trim).filter(|s| !s.is_empty()) {
            let refs = resolve_object_reference(doc, sel);
            let preferred = refs
                .iter()
                .copied()
                .find(|&id| {
                    matches!(
                        doc.object_payload_ref(id),
                        Some(Payload::Node(n)) if n.kind() == duckx_core::NodeKind::ImageOutput
                    )
                })
                .or_else(|| refs.first().copied())
                .or_else(|| doc.object_by_key(sel))
                .or_else(|| doc.objects_by_name(sel).into_iter().next());
            let Some(id) = preferred else {
                return LiveHandleResult::Ready(LiveResponse::err(
                    "not_found",
                    format!("No sink node matching `{sel}`"),
                ));
            };
            id
        } else {
            let found = doc.stack_order().into_iter().find(|&id| {
                matches!(
                    doc.object_payload_ref(id),
                    Some(Payload::Node(n)) if n.kind() == duckx_core::NodeKind::ImageOutput
                )
            });
            let Some(id) = found else {
                return LiveHandleResult::Ready(LiveResponse::err(
                    "not_found",
                    "No ImageOutput sink node found in document",
                ));
            };
            id
        };

        let sink_format = match doc.object_payload(sink_id) {
            Some(Payload::Node(node)) => match &node.params {
                duckx_core::NodeParams::ImageOutput(settings) => settings.format,
                _ => {
                    return LiveHandleResult::Ready(LiveResponse::err(
                        "usage",
                        "Selected node is not a valid ImageOutput sink",
                    ));
                }
            },
            _ => {
                return LiveHandleResult::Ready(LiveResponse::err(
                    "usage",
                    "Selected object is not a valid ImageOutput sink",
                ));
            }
        };

        let target_format = match format.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => match duckx_core::OutputImageFormat::parse(raw) {
                Some(fmt) => fmt,
                None => {
                    return LiveHandleResult::Ready(LiveResponse::err(
                        "usage",
                        format!(
                            "Unsupported render-node format `{raw}` (expected png, jpeg, tiff, exr, webp, bmp, tga, qoi, hdr, or pnm)"
                        ),
                    ));
                }
            },
            None => sink_format,
        };

        let resolution = match max_edge {
            Some(px) => duckx_render::EvalResolution::Preview(
                duckx_core::PreviewResolution::LongEdge(px.clamp(64, 16384)),
            ),
            None => duckx_render::EvalResolution::Full,
        };

        let sink_key = doc
            .object(sink_id)
            .map(|o| o.key().to_string())
            .unwrap_or_default();
        let epoch = self.session.epoch();
        let extra_fonts = Self::discover_live_fonts();
        let images = &self.images;
        let Some(snapshot) = duckx_render::NodeEvalSnapshot::capture_with_fonts(
            doc,
            sink_id,
            resolution,
            None,
            |asset| images.decoded(asset).cloned(),
            &extra_fonts,
        ) else {
            return LiveHandleResult::Ready(LiveResponse::err(
                "render",
                "Selected node is not a valid ImageOutput sink",
            ));
        };

        let shared_cache = self.nodes.engine.shared_cache();
        let py_worker = std::sync::Arc::clone(&self.ai.python_worker);
        LiveHandleResult::Background(Box::new(move || {
            let py_exec = crate::editor::python_executor::PythonNodeExecutor::new(py_worker);
            let decoded = match duckx_render::eval_snapshot_blocking_with_cache(
                &snapshot,
                &shared_cache,
                Some(&py_exec),
            ) {
                Ok(img) => img,
                Err(e) => return LiveResponse::err("render", e),
            };
            let encoded = match duckx_render::encode_image(
                &decoded,
                target_format,
                &duckx_render::ImageEncodeOptions::default(),
            ) {
                Ok(b) => b,
                Err(e) => return LiveResponse::err("render", e),
            };

            let mut payload = json!({
                "ok": true,
                "sink": sink_key,
                "format": target_format.as_str(),
                "mime": target_format.mime_type(),
                "width": decoded.width,
                "height": decoded.height,
                "channels": decoded.channel_count(),
                "has_alpha": decoded.has_transparency(),
                "custom_channels": decoded.extra_channel_names(),
                "bytes": encoded.len(),
                "data_base64": duckx_core::encode_base64(&encoded),
                "epoch": epoch,
            });
            if include_preview && !target_format.is_web_previewable() {
                match duckx_render::encode_png(&decoded) {
                    Ok(png) => {
                        payload["preview_png_base64"] =
                            serde_json::Value::String(duckx_core::encode_base64(&png));
                    }
                    Err(e) => return LiveResponse::err("render", e),
                }
            }
            LiveResponse::ok(payload)
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_live_export(
        &self,
        ref_selector: Option<&str>,
        frame: Option<&str>,
        keys: &[String],
        format: Option<&str>,
        scale: Option<f32>,
        padding: f32,
        background: Option<[f32; 4]>,
    ) -> LiveHandleResult {
        if ref_selector.is_some() && (frame.is_some() || !keys.is_empty()) {
            return LiveHandleResult::Ready(LiveResponse::err(
                "usage",
                "`ref_selector` cannot be combined with `frame` or `keys`",
            ));
        }
        if frame.is_some() && !keys.is_empty() {
            return LiveHandleResult::Ready(LiveResponse::err(
                "usage",
                "`frame` and `keys` are mutually exclusive",
            ));
        }
        if !padding.is_finite() || padding < 0.0 {
            return LiveHandleResult::Ready(LiveResponse::err(
                "usage",
                "`padding` must be finite and >= 0",
            ));
        }
        if let Some(s) = scale
            && (!s.is_finite() || s <= 0.0)
        {
            return LiveHandleResult::Ready(LiveResponse::err(
                "usage",
                "`scale` must be finite and > 0",
            ));
        }

        let doc = self.session.document();
        let mut target_ids: Vec<ObjectId> = Vec::new();
        if let Some(sel) = ref_selector {
            let ids = resolve_object_reference(doc, sel);
            if ids.is_empty() {
                return LiveHandleResult::Ready(LiveResponse::err(
                    "not_found",
                    format!("No object matching `{sel}`"),
                ));
            }
            target_ids.extend(ids);
        } else if let Some(sel) = frame {
            if let Some(id) = doc
                .object_by_key(sel)
                .filter(|&id| duckx_core::is_frame(doc, id))
            {
                target_ids.push(id);
            } else {
                let matches: Vec<ObjectId> = doc
                    .objects_by_name(sel)
                    .into_iter()
                    .filter(|&id| duckx_core::is_frame(doc, id))
                    .collect();
                match matches.len() {
                    1 => target_ids.push(matches[0]),
                    0 => {
                        return LiveHandleResult::Ready(LiveResponse::err(
                            "not_found",
                            format!("Container `{sel}` not found"),
                        ));
                    }
                    n => {
                        return LiveHandleResult::Ready(LiveResponse::err(
                            "usage",
                            format!("Container name `{sel}` is ambiguous ({n} matches); pass its key"),
                        ));
                    }
                }
            }
        } else {
            for key in keys {
                let Some(id) = doc.object_by_key(key) else {
                    return LiveHandleResult::Ready(LiveResponse::err(
                        "not_found",
                        format!("Object key `{key}` not found"),
                    ));
                };
                target_ids.push(id);
            }
        }

        let bg = background.map(|[r, g, b, a]| Rgba::new(r, g, b, a));
        let fmt_raw = format
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let epoch = self.session.epoch();

        if fmt_raw == "svg" {
            return LiveHandleResult::Ready(
                match duckx_render::export_document_objects_to_svg(doc, &target_ids, padding, bg) {
                    Ok(output) => {
                        let bytes = output.svg.as_bytes();
                        LiveResponse::ok(json!({
                            "ok": true,
                            "format": "svg",
                            "mime": "image/svg+xml",
                            "width": output.width.round().max(1.0) as u32,
                            "height": output.height.round().max(1.0) as u32,
                            "bytes": bytes.len(),
                            "data_base64": duckx_core::encode_base64(bytes),
                            "epoch": epoch,
                        }))
                    }
                    Err(e) => LiveResponse::err("render", e),
                },
            );
        }

        let (canonical_fmt, raster_fmt, mime) = match fmt_raw.as_str() {
            "png" => ("png", duckx_render::RasterFormat::Png, "image/png"),
            "jpg" | "jpeg" => ("jpeg", duckx_render::RasterFormat::Jpeg, "image/jpeg"),
            "webp" => ("webp", duckx_render::RasterFormat::WebP, "image/webp"),
            "bmp" => ("bmp", duckx_render::RasterFormat::Bmp, "image/bmp"),
            "tga" => ("tga", duckx_render::RasterFormat::Tga, "image/tga"),
            "qoi" => ("qoi", duckx_render::RasterFormat::Qoi, "image/qoi"),
            "tif" | "tiff" => ("tiff", duckx_render::RasterFormat::Tiff, "image/tiff"),
            other => {
                return LiveHandleResult::Ready(LiveResponse::err(
                    "usage",
                    format!(
                        "Unsupported export format `{other}` (expected png, jpeg, webp, bmp, tga, qoi, tiff, svg)"
                    ),
                ));
            }
        };

        let opts = duckx_render::DocumentRasterOptions {
            format: raster_fmt,
            extra_fonts: &[],
            scale,
            padding,
            background: bg,
            include_cards_and_frames: true,
            ..duckx_render::DocumentRasterOptions::default()
        };
        let images = &self.images;
        let collected = match duckx_render::collect_document_raster_items_for_export(
            doc,
            &target_ids,
            &opts,
            |asset| images.decoded(asset).cloned(),
        ) {
            Ok(c) => c,
            Err(e) => return LiveHandleResult::Ready(LiveResponse::err("render", e)),
        };
        let extra_fonts = if collected.has_text {
            Self::discover_live_fonts()
        } else {
            Vec::new()
        };
        let composite = duckx_render::RasterCompositeOptions {
            scale,
            padding,
            background: bg,
        };
        LiveHandleResult::Background(Box::new(move || {
            match duckx_render::rasterize_items_with_options(
                &collected.items,
                raster_fmt,
                &extra_fonts,
                &composite,
            ) {
                Ok(output) => LiveResponse::ok(json!({
                    "ok": true,
                    "format": canonical_fmt,
                    "mime": mime,
                    "width": output.pixel_width,
                    "height": output.pixel_height,
                    "bytes": output.encoded_bytes.len(),
                    "data_base64": duckx_core::encode_base64(&output.encoded_bytes),
                    "epoch": epoch,
                })),
                Err(e) => LiveResponse::err("render", e),
            }
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_live_inspect(
        &self,
        mode: &str,
        ref_selector: Option<&str>,
        tree: bool,
        keys: &[String],
        kind: Option<&str>,
        name: Option<&str>,
        parent: Option<&str>,
        in_rect: Option<[f32; 4]>,
        in_viewport: bool,
        full: bool,
        sockets: bool,
        text: bool,
        width: Option<usize>,
        height: Option<usize>,
        cx: &Context<Self>,
    ) -> LiveResponse {
        if mode == "clipboard" {
            let bundle = match crate::clipboard::read_clipboard_action(cx) {
                crate::clipboard::ClipboardPasteAction::Bundle { bundle, .. } => Some(bundle),
                _ => self.session.clipboard().cloned(),
            };
            return LiveResponse::ok(duckx_core::inspect_clipboard_json(bundle.as_ref(), full));
        }
        let doc = self.session.document();
        if mode == "viewport" {
            let vp = self.session.context().viewport();
            return if text {
                LiveResponse::ok(json!({ "text": duckx_core::format_viewport_text(doc, &vp) }))
            } else {
                LiveResponse::ok(duckx_core::inspect_viewport_json(doc, &vp, true))
            };
        }
        let in_rect = in_rect.or_else(|| {
            in_viewport.then(|| {
                let wb = self.session.context().viewport().world_bounds();
                [wb.min.x, wb.min.y, wb.width(), wb.height()]
            })
        });
        let opts = InspectOptions {
            include_data: full,
            include_sockets: sockets,
        };
        let obs_opts = duckx_core::ObserveOptions {
            viewport: Some(self.session.context().viewport().world_bounds()),
            ..Default::default()
        };
        let normalized = if mode.is_empty() { "summary" } else { mode };
        match normalized {
            "context" => {
                let ctx = self.build_live_context();
                if text {
                    LiveResponse::ok(json!({ "text": duckx_core::format_live_context_text(&ctx) }))
                } else {
                    match serde_json::to_value(ctx) {
                        Ok(v) => LiveResponse::ok(v),
                        Err(e) => LiveResponse::err("serialize", e.to_string()),
                    }
                }
            }
            "observe" => {
                if let Some(sel) = ref_selector {
                    let ids = resolve_object_reference(doc, sel);
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                    }
                    LiveResponse::ok(json!({ "text": duckx_core::observe_subtree_text(doc, &ids, &obs_opts) }))
                } else if !keys.is_empty() {
                    let mut ids: Vec<ObjectId> = keys
                        .iter()
                        .filter_map(|k| doc.object_by_key(k))
                        .collect();
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", "No matching objects found");
                    }
                    if tree {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    LiveResponse::ok(json!({ "text": duckx_core::observe_ids_text(doc, &ids, &obs_opts) }))
                } else if let Some(r) = in_rect {
                    let rect = rect_from_xywh(r);
                    let ids: Vec<ObjectId> = doc
                        .iter_objects()
                        .filter_map(|(id, _)| {
                            doc.world_aabb(id)
                                .is_some_and(|b| b.intersects(rect))
                                .then_some(id)
                        })
                        .collect();
                    LiveResponse::ok(json!({ "text": duckx_core::observe_ids_text(doc, &ids, &obs_opts) }))
                } else {
                    LiveResponse::ok(json!({ "text": duckx_core::observe_document_text(doc, &obs_opts) }))
                }
            }
            "spatial" => {
                let sp_opts = duckx_core::SpatialOptions {
                    viewport: Some(self.session.context().viewport().world_bounds()),
                    ..Default::default()
                };
                let report = if let Some(sel) = ref_selector {
                    let ids = resolve_object_reference(doc, sel);
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                    }
                    let scoped = collect_subtree_ids(doc, &ids);
                    duckx_core::analyze_spatial_ids(doc, &scoped, &sp_opts)
                } else if !keys.is_empty() {
                    let mut ids: Vec<ObjectId> = keys
                        .iter()
                        .filter_map(|k| doc.object_by_key(k))
                        .collect();
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", "No matching objects found");
                    }
                    if tree {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else if let Some(r) = in_rect {
                    let rect = rect_from_xywh(r);
                    let ids: Vec<ObjectId> = doc
                        .iter_objects()
                        .filter_map(|(id, _)| {
                            doc.world_aabb(id)
                                .is_some_and(|b| b.intersects(rect))
                                .then_some(id)
                        })
                        .collect();
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else {
                    duckx_core::analyze_spatial(doc, &sp_opts)
                };
                if text {
                    LiveResponse::ok(json!({ "text": report.to_text() }))
                } else {
                    match serde_json::to_value(report) {
                        Ok(v) => LiveResponse::ok(v),
                        Err(e) => LiveResponse::err("serialize", e.to_string()),
                    }
                }
            }
            "map" => {
                let mut map_opts = duckx_core::MapOptions {
                    frame_rect: in_rect.map(rect_from_xywh),
                    viewport: Some(self.session.context().viewport().world_bounds()),
                    ..Default::default()
                };
                if let Some(w) = width {
                    map_opts.width = w;
                }
                if let Some(h) = height {
                    map_opts.height = h;
                }
                let out = if let Some(sel) = ref_selector {
                    let ids = resolve_object_reference(doc, sel);
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                    }
                    let scoped = collect_subtree_ids(doc, &ids);
                    duckx_core::render_ascii_map_ids(doc, &scoped, &map_opts)
                } else if !keys.is_empty() {
                    let mut ids: Vec<ObjectId> = keys
                        .iter()
                        .filter_map(|k| doc.object_by_key(k))
                        .collect();
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", "No matching objects found");
                    }
                    if tree {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    duckx_core::render_ascii_map_ids(doc, &ids, &map_opts)
                } else {
                    duckx_core::render_ascii_map(doc, &map_opts)
                };
                LiveResponse::ok(json!({ "text": out }))
            }
            "summary" | "full" => {
                if text {
                    let out = if let Some(sel) = ref_selector {
                        let ids = resolve_object_reference(doc, sel);
                        if ids.is_empty() {
                            return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                        }
                        duckx_core::observe_subtree_text(doc, &ids, &obs_opts)
                    } else {
                        duckx_core::observe_document_text(doc, &obs_opts)
                    };
                    return LiveResponse::ok(json!({ "text": out }));
                }
                let want_full = full || normalized == "full";
                let ropts = InspectOptions {
                    include_data: want_full,
                    include_sockets: sockets,
                };
                let value = if let Some(sel) = ref_selector {
                    let ids = resolve_object_reference(doc, sel);
                    if ids.is_empty() {
                        return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                    }
                    let insp = inspect_subtree_with_options(doc, &ids, ropts);
                    serde_json::to_value(insp)
                } else {
                    let insp = inspect_document_with_options(doc, ropts);
                    serde_json::to_value(insp)
                };
                match value {
                    Ok(v) => LiveResponse::ok(v),
                    Err(e) => LiveResponse::err("serialize", e.to_string()),
                }
            }
            "get" => {
                let mut ids = Vec::new();
                if let Some(sel) = ref_selector {
                    ids.extend(resolve_object_reference(doc, sel));
                }
                for key in keys {
                    if let Some(id) = doc.object_by_key(key) {
                        ids.push(id);
                    }
                }
                if ids.is_empty() {
                    return LiveResponse::err("not_found", "No matching objects found");
                }
                let final_ids = if tree {
                    collect_subtree_ids(doc, &ids)
                } else {
                    ids
                };
                if text {
                    return LiveResponse::ok(
                        json!({ "text": duckx_core::observe_ids_text(doc, &final_ids, &obs_opts) }),
                    );
                }
                let items: Vec<_> = final_ids
                    .into_iter()
                    .filter_map(|id| inspect_object_with_options(doc, id, opts))
                    .collect();
                match serde_json::to_value(items) {
                    Ok(v) => LiveResponse::ok(v),
                    Err(e) => LiveResponse::err("serialize", e.to_string()),
                }
            }
            "query" => {
                let rect = in_rect.map(rect_from_xywh);
                let mut matched_ids = Vec::new();
                for (id, obj) in doc.iter_objects() {
                    if let Some(k) = kind {
                        let kf = k.trim();
                        let ok = if let Some(nk) = kf.strip_prefix("node:") {
                            matches!(
                                doc.object_payload_ref(id),
                                Some(Payload::Node(n)) if n.kind().as_str().eq_ignore_ascii_case(nk)
                            )
                        } else {
                            let canonical = duckx_core::canonical_kind_name(kf);
                            doc.object_payload_ref(id)
                                .is_some_and(|p| duckx_core::payload_kind(p) == canonical)
                        };
                        if !ok {
                            continue;
                        }
                    }
                    if let Some(n) = name
                        && !obj.name().to_ascii_lowercase().contains(&n.to_ascii_lowercase())
                    {
                        continue;
                    }
                    if let Some(p_key) = parent {
                        let matches = if matches!(p_key, "root" | "none") {
                            obj.parent().is_none()
                        } else {
                            obj.parent()
                                .and_then(|pid| doc.object(pid))
                                .is_some_and(|po| po.key() == p_key)
                        };
                        if !matches {
                            continue;
                        }
                    }
                    if let Some(r) = rect
                        && !doc.world_aabb(id).is_some_and(|b| b.intersects(r))
                    {
                        continue;
                    }
                    matched_ids.push(id);
                }
                if text {
                    return LiveResponse::ok(
                        json!({ "text": duckx_core::observe_ids_text(doc, &matched_ids, &obs_opts) }),
                    );
                }
                let items: Vec<_> = matched_ids
                    .into_iter()
                    .filter_map(|id| inspect_object_with_options(doc, id, opts))
                    .collect();
                match serde_json::to_value(items) {
                    Ok(v) => LiveResponse::ok(v),
                    Err(e) => LiveResponse::err("serialize", e.to_string()),
                }
            }
            "lint" => {
                let report = lint_document(doc, &LintOptions::default());
                if text {
                    return LiveResponse::ok(json!({ "ok": report.ok, "text": report.summary_text() }));
                }
                match serde_json::to_value(report) {
                    Ok(v) => LiveResponse::ok(v),
                    Err(e) => LiveResponse::err("serialize", e.to_string()),
                }
            }
            "flows" => {
                let flows = if let Some(sel) = ref_selector {
                    let roots = resolve_object_reference(doc, sel);
                    if roots.is_empty() {
                        return LiveResponse::err("not_found", format!("No object matching `{sel}`"));
                    }
                    let subtree_keys: HashSet<String> = collect_subtree_ids(doc, &roots)
                        .into_iter()
                        .filter_map(|id| doc.object(id).map(|o| o.key().to_string()))
                        .collect();
                    let touches = |end: &duckx_core::FlowEndInspect| {
                        matches!(
                            end,
                            duckx_core::FlowEndInspect::Object { key, .. }
                                if subtree_keys.contains(key)
                        )
                    };
                    inspect_flows(doc)
                        .into_iter()
                        .filter(|f| touches(&f.from) || touches(&f.to))
                        .collect()
                } else {
                    inspect_flows(doc)
                };
                if text {
                    LiveResponse::ok(json!({ "text": flows_text(&flows) }))
                } else {
                    match serde_json::to_value(flows) {
                        Ok(v) => LiveResponse::ok(v),
                        Err(e) => LiveResponse::err("serialize", e.to_string()),
                    }
                }
            }
            "sockets" => {
                let target_id = if let Some(sel) = ref_selector {
                    resolve_object_reference(doc, sel).into_iter().next()
                } else if let Some(key) = keys.first() {
                    doc.object_by_key(key)
                } else if let Some(n) = name {
                    doc.objects_by_name(n).into_iter().next()
                } else {
                    return LiveResponse::err(
                        "usage",
                        "Provide `ref_selector`, `keys`, or `name` for live `sockets` inspect",
                    );
                };
                let Some(id) = target_id else {
                    return LiveResponse::err("not_found", "No matching object found");
                };
                let Some(info) = duckx_core::inspect_object(doc, id, false) else {
                    return LiveResponse::err("not_found", "Object payload missing");
                };
                LiveResponse::ok(json!({
                    "ok": true,
                    "key": info.key,
                    "name": info.name,
                    "kind": info.kind,
                    "sockets": info.sockets,
                }))
            }
            other => LiveResponse::err(
                "unsupported",
                format!("Live inspect mode `{other}` is not supported over live bridge"),
            ),
        }
    }

    /// Non-interactive multi-agent virtual cursors, progressive stroke traces,
    /// Box-Draft drag previews, and arrival pulses projected in screen space.
    pub(crate) fn live_ai_cursor_layer(
        &self,
        theme: &Theme,
        density: Density,
        window: &mut Window,
    ) -> Option<AnyElement> {
        let now = Instant::now();
        if !self.live_bridge.is_visible(now) {
            return None;
        }
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom().max(0.05);

        let mut stroke_specs: Vec<(Vec<Vec2>, gpui::Hsla, f32)> = Vec::new();
        let mut root = div().absolute().inset_0();

        for name in &self.live_bridge.agent_order {
            let Some(track) = self.live_bridge.agents.get(name) else {
                continue;
            };
            if !track.is_visible(now) {
                continue;
            }
            let accent = resolve_agent_color(track, theme);

            // Progressive draw-in previews (PathTrace, FlowTrace, BoxDraft).
            if let Some(active) = &track.active_step
                && let StepPhase::Draw { progress, .. } = active.phase
            {
                match &active.gesture {
                    DrawGesture::PathTrace {
                        polylines,
                        total_len,
                        stroke_color,
                        stroke_width,
                    } => {
                        let color = stroke_color.map(rgba_to_ui).unwrap_or(accent);
                        let mut rem = progress * total_len;
                        let sw = (stroke_width * zoom).max(2.0);
                        for poly in polylines {
                            if rem <= 0.0 {
                                break;
                            }
                            let len = polyline_length(poly);
                            let partial = partial_polyline(poly, rem.min(len));
                            if partial.len() >= 2 {
                                let screen_pts: Vec<Vec2> = partial
                                    .into_iter()
                                    .map(|p| viewport.world_to_screen(p))
                                    .collect();
                                stroke_specs.push((screen_pts, gpui_duckx::to_hsla(color), sw));
                            }
                            rem -= len;
                        }
                    }
                    DrawGesture::FlowTrace {
                        polyline,
                        total_len,
                        stroke_color,
                        stroke_width,
                    } => {
                        let color = stroke_color.map(rgba_to_ui).unwrap_or(accent);
                        let partial = partial_polyline(polyline, progress * total_len);
                        if partial.len() >= 2 {
                            let screen_pts: Vec<Vec2> = partial
                                .into_iter()
                                .map(|p| viewport.world_to_screen(p))
                                .collect();
                            let sw = (stroke_width * zoom).max(2.0);
                            stroke_specs.push((screen_pts, gpui_duckx::to_hsla(color), sw));
                        }
                    }
                    DrawGesture::BoxDraft { bounds } => {
                        let tl = viewport.world_to_screen(bounds.min);
                        let cur = track
                            .cursor_world
                            .map(|p| viewport.world_to_screen(p))
                            .unwrap_or_else(|| viewport.world_to_screen(bounds.max));
                        let left = tl.x.min(cur.x);
                        let top = tl.y.min(cur.y);
                        let w = (cur.x - tl.x).abs().max(2.0);
                        let h = (cur.y - tl.y).abs().max(2.0);
                        let mut fill = accent;
                        fill.a *= 0.12;
                        root = root.child(
                            div()
                                .absolute()
                                .left(px(left))
                                .top(px(top))
                                .w(px(w))
                                .h(px(h))
                                .rounded(px(4.0))
                                .border_2()
                                .border_color(gpui_duckx::to_hsla(accent))
                                .bg(gpui_duckx::to_hsla(fill)),
                        );
                    }
                    DrawGesture::PointFocus { .. } => {}
                }
            }

            // Arrival pulses.
            for pulse in &track.arrival_pulses {
                let elapsed = now.saturating_duration_since(pulse.started_at).as_secs_f32();
                let t = (elapsed / PULSE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                let tl = viewport.world_to_screen(pulse.bounds.min);
                let br = viewport.world_to_screen(pulse.bounds.max);
                let expand = t * 6.0;
                let mut color = accent;
                color.a *= (1.0 - t) * 0.85;
                root = root.child(
                    div()
                        .absolute()
                        .left(px(tl.x - expand))
                        .top(px(tl.y - expand))
                        .w(px((br.x - tl.x + expand * 2.0).max(2.0)))
                        .h(px((br.y - tl.y + expand * 2.0).max(2.0)))
                        .rounded(px(6.0))
                        .border_2()
                        .border_color(gpui_duckx::to_hsla(color)),
                );
            }
        }

        if !stroke_specs.is_empty() {
            root = root.child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let origin = bounds.origin;
                        for (pts, color, width) in &stroke_specs {
                            if pts.len() < 2 {
                                continue;
                            }
                            let mut pb = PathBuilder::stroke(px(*width));
                            pb.move_to(point(origin.x + px(pts[0].x), origin.y + px(pts[0].y)));
                            for p in &pts[1..] {
                                pb.line_to(point(origin.x + px(p.x), origin.y + px(p.y)));
                            }
                            if let Ok(built) = pb.build() {
                                window.paint_path(built, *color);
                            }
                        }
                    },
                )
                .size_full(),
            );
        }

        // Paint cursors on top of strokes and pulses.
        let cursor_shadows = floating_drag_shadows(theme);
        let cursor_shadow_tex = cached_cursor_shadow_image(&cursor_shadows, window);
        for name in &self.live_bridge.agent_order {
            let Some(track) = self.live_bridge.agents.get(name) else {
                continue;
            };
            if !track.is_visible(now) {
                continue;
            }
            let Some(world) = track.cursor_world else {
                continue;
            };
            let screen = viewport.world_to_screen(world);
            let accent = resolve_agent_color(track, theme);
            let border = cursor_border_color(theme);
            let badge_fg = cursor_badge_text_color(accent);
            let label = track.label();
            let mut pointer_box = div().relative().w(px(44.0)).h(px(44.0));
            if let Some((pad, sw, sh, ref shadow_img)) = cursor_shadow_tex {
                pointer_box = pointer_box.child(
                    div()
                        .absolute()
                        .left(px(-(pad as f32)))
                        .top(px(-(pad as f32)))
                        .w(px(sw as f32))
                        .h(px(sh as f32))
                        .child(img(Arc::clone(shadow_img)).size_full()),
                );
            }
            pointer_box = pointer_box
                .child(
                    div()
                        .absolute()
                        .left(px(2.0))
                        .top(px(2.0))
                        .child(
                            Icon::new("pointer-2")
                                .filled()
                                .size(px(40.0))
                                .color(accent)
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .child(
                            Icon::new("pointer-2")
                                .outline()
                                .size(px(44.0))
                                .color(border)
                                .theme(theme.clone()),
                        ),
                );
            root = root.child(
                div()
                    .absolute()
                    .left(px(screen.x - 5.0))
                    .top(px(screen.y - 5.0))
                    .flex()
                    .flex_row()
                    .items_start()
                    .child(pointer_box)
                    .child(
                        div()
                            .mt(px(26.0))
                            .ml(px(-10.0))
                            .child(
                                Frame::small()
                                    .fill(accent)
                                    .border_color(border)
                                    .bordered(true)
                                    .shadows(cursor_shadows.clone())
                                    .theme(theme.clone())
                                    .density(density)
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.5))
                                            .child(
                                                UiText::new(SharedString::from(label))
                                                    .xs()
                                                    .medium()
                                                    .color(badge_fg)
                                                    .nowrap()
                                                    .theme(theme.clone()),
                                            ),
                                    ),
                            ),
                    ),
            );
        }

        Some(root.into_any_element())
    }

    /// Top-center Floating Island bar showing all active AI agents, per-agent Follow toggles,
    /// global 1x/2x speed toggle, and Instant flush.
    pub(crate) fn live_ai_presence_bar_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = Instant::now();
        let visible_names: Vec<String> = self
            .live_bridge
            .agent_order
            .iter()
            .filter(|name| {
                self.live_bridge
                    .agents
                    .get(name.as_str())
                    .is_some_and(|t| t.is_visible(now))
            })
            .cloned()
            .collect();
        if visible_names.is_empty() {
            return None;
        }

        let view = cx.entity();
        let total_pending = self.live_bridge.pending_count();
        let single_mode = visible_names.len() == 1;
        let speed_label = if self.live_bridge.speed_multiplier >= 1.5 {
            "2x"
        } else {
            "1x"
        };

        let mut island = Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .bordered(true)
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                Icon::new("sparkles")
                    .size(px(14.0))
                    .color(theme.accent)
                    .theme(theme.clone()),
            );

        for name in &visible_names {
            let Some(track) = self.live_bridge.agents.get(name.as_str()) else {
                continue;
            };
            let accent = resolve_agent_color(track, theme);
            let pending = track.pending_count();
            let is_followed = self.live_bridge.followed_agent.as_deref() == Some(name.as_str());
            let chip_label = if single_mode {
                if pending > 0 {
                    format!("{} ({pending})", track.label())
                } else {
                    track.label()
                }
            } else if pending > 0 {
                format!("{} ({pending})", track.name)
            } else {
                track.name.clone()
            };
            let agent_key = name.clone();
            island = island.child(
                Button::new(SharedString::from(chip_label))
                    .id(SharedString::from(format!("live-ai-follow-{name}")))
                    .small()
                    .ghost()
                    .selected(is_followed)
                    .tooltip(if is_followed {
                        "Stop following this AI cursor"
                    } else {
                        "Follow this AI cursor"
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            let target = agent_key.clone();
                            view.update(cx, |this, cx| {
                                if this.live_bridge.followed_agent.as_deref()
                                    == Some(target.as_str())
                                {
                                    this.live_bridge.followed_agent = None;
                                    this.camera_motion.reset_follow_velocity();
                                } else {
                                    this.camera_motion.reset();
                                    this.live_bridge.followed_agent = Some(target);
                                    this.ensure_live_anim_pump(cx);
                                }
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
            // Tiny color dot indicator beside chip.
            island = island.child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .bg(gpui_duckx::to_hsla(accent)),
            );
        }

        island = island.child(
            Button::new(speed_label)
                .id("live-ai-speed-toggle")
                .small()
                .ghost()
                .tooltip("Toggle AI playback speed (1x / 2x)")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.live_bridge.speed_multiplier =
                                if this.live_bridge.speed_multiplier >= 1.5 {
                                    1.0
                                } else {
                                    2.0
                                };
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
        );

        if total_pending > 0 {
            island = island.child(
                Button::icon_square("player-track-next")
                    .id("live-ai-flush")
                    .small()
                    .ghost()
                    .tooltip("Skip AI playback animation (Instant)")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.live_bridge.flush_playback();
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        } else {
            island = island.child(
                Button::icon_square("x")
                    .id("live-ai-dismiss")
                    .small()
                    .ghost()
                    .tooltip("Hide AI status bar")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                for track in this.live_bridge.agents.values_mut() {
                                    track.dismissed = true;
                                }
                                this.live_bridge.followed_agent = None;
                                this.camera_motion.reset_follow_velocity();
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let chrome_row_h = density.sizes().button_lg
            + theme.frame.padding(gpui_duckx::FrameTier::Medium) * 2.0
            + gpui_duckx::chrome_layout::CHROME_GAP;
        let mut top_offset =
            gpui_duckx::chrome_layout::title_bar_height() + gpui_duckx::chrome_layout::CHROME_GAP;
        if self.has_docked_object_bar() {
            top_offset += chrome_row_h;
        }
        if self.session.isolated_group().is_some() {
            top_offset += chrome_row_h;
        }

        Some(
            div()
                .absolute()
                .top(px(top_offset))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(island),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_line_gesture(x0: f32, y0: f32, x1: f32, y1: f32) -> DrawGesture {
        let poly = vec![
            Vec2::new(x0, y0),
            Vec2::new((x0 + x1) * 0.5, (y0 + y1) * 0.5 + 40.0),
            Vec2::new(x1, y1),
        ];
        let total_len = polyline_length(&poly);
        DrawGesture::PathTrace {
            polylines: vec![poly],
            total_len,
            stroke_color: None,
            stroke_width: 4.0,
        }
    }

    #[test]
    fn entry_glide_and_path_trace_moves_cursor_along_curve_before_reveal() {
        let mut state = LiveBridgeState::new_offline();
        let now = Instant::now();
        let id = ObjectId::from_parts(0, 1).unwrap();
        let center = Vec2::new(0.0, 0.0);

        state.enqueue_steps(
            Some("Claude".into()),
            None,
            vec![QueuedCursorStep {
                highlight_bounds: Some(Aabb {
                    min: Vec2::new(100.0, 100.0),
                    max: Vec2::new(220.0, 200.0),
                }),
                object_id: Some(id),
                is_created: true,
                action_label: "Create Path".into(),
                batch_label: Some("Heart".into()),
                gesture: sample_line_gesture(100.0, 100.0, 220.0, 100.0),
            }],
            Some("Heart".into()),
            center,
            now,
        );

        let track = state.agents.get("Claude").unwrap();
        // Entry glide starts near viewport center, NOT teleported to (100, 100).
        let initial = track.cursor_world.unwrap();
        assert!((initial.x - 100.0).abs() > 10.0);
        assert!(state.pending_reveal.contains(&id));

        // Finish approach -> enters Draw phase, still hidden.
        let after_approach = now + Duration::from_millis(500);
        state.tick_animation(after_approach);
        assert!(state.pending_reveal.contains(&id));
        assert!(matches!(
            state.agents["Claude"].active_step.as_ref().unwrap().phase,
            StepPhase::Draw { .. }
        ));

        // Finish draw -> object revealed and pulse emitted.
        let after_draw = after_approach + Duration::from_millis(1000);
        state.tick_animation(after_draw);
        assert!(!state.pending_reveal.contains(&id));
        assert_eq!(state.pending_count(), 0);
        assert!(!state.agents["Claude"].arrival_pulses.is_empty());
    }

    #[test]
    fn box_draft_drags_from_min_to_max_before_reveal() {
        let mut state = LiveBridgeState::new_offline();
        let now = Instant::now();
        let id = ObjectId::from_parts(0, 2).unwrap();
        let bounds = Aabb {
            min: Vec2::new(50.0, 60.0),
            max: Vec2::new(250.0, 180.0),
        };
        state.enqueue_steps(
            Some("AI".into()),
            None,
            vec![QueuedCursorStep {
                highlight_bounds: Some(bounds),
                object_id: Some(id),
                is_created: true,
                action_label: "Create Container".into(),
                batch_label: None,
                gesture: DrawGesture::BoxDraft { bounds },
            }],
            None,
            Vec2::ZERO,
            now,
        );

        let t1 = now + Duration::from_millis(500);
        state.tick_animation(t1);
        assert!(state.pending_reveal.contains(&id));
        assert_eq!(state.agents["AI"].cursor_world, Some(bounds.min));

        let t2 = t1 + Duration::from_millis(180);
        state.tick_animation(t2);
        let mid = state.agents["AI"].cursor_world.unwrap();
        assert!(mid.x > bounds.min.x && mid.x < bounds.max.x);
        assert!(mid.y > bounds.min.y && mid.y < bounds.max.y);

        let t3 = t1 + Duration::from_millis(600);
        state.tick_animation(t3);
        assert!(!state.pending_reveal.contains(&id));
        assert_eq!(state.agents["AI"].cursor_world, Some(bounds.max));
    }

    #[test]
    fn multi_agent_concurrent_tracks_independent_queues_and_follow() {
        let mut state = LiveBridgeState::new_offline();
        let now = Instant::now();
        let id_a = ObjectId::from_parts(0, 1).unwrap();
        let id_b = ObjectId::from_parts(0, 2).unwrap();

        state.enqueue_steps(
            Some("Claude".into()),
            None,
            vec![QueuedCursorStep {
                highlight_bounds: None,
                object_id: Some(id_a),
                is_created: true,
                action_label: "Create A".into(),
                batch_label: None,
                gesture: DrawGesture::BoxDraft {
                    bounds: Aabb {
                        min: Vec2::new(0.0, 0.0),
                        max: Vec2::new(100.0, 100.0),
                    },
                },
            }],
            None,
            Vec2::ZERO,
            now,
        );
        state.enqueue_steps(
            Some("Gemini".into()),
            None,
            vec![QueuedCursorStep {
                highlight_bounds: None,
                object_id: Some(id_b),
                is_created: true,
                action_label: "Create B".into(),
                batch_label: None,
                gesture: DrawGesture::BoxDraft {
                    bounds: Aabb {
                        min: Vec2::new(300.0, 200.0),
                        max: Vec2::new(420.0, 320.0),
                    },
                },
            }],
            None,
            Vec2::ZERO,
            now,
        );

        assert_eq!(state.agent_order.len(), 2);
        assert_ne!(
            state.agents["Claude"].color_slot,
            state.agents["Gemini"].color_slot
        );
        assert!(state.pending_reveal.contains(&id_a));
        assert!(state.pending_reveal.contains(&id_b));

        state.followed_agent = Some("Gemini".into());
        assert_eq!(
            state.followed_cursor(),
            state.agents["Gemini"].cursor_world
        );

        state.disengage_follow();
        assert!(state.followed_cursor().is_none());

        state.flush_playback();
        assert!(state.pending_reveal.is_empty());
        assert_eq!(state.pending_count(), 0);
        assert_eq!(
            state.agents["Claude"].cursor_world,
            Some(Vec2::new(100.0, 100.0))
        );
        assert_eq!(
            state.agents["Gemini"].cursor_world,
            Some(Vec2::new(420.0, 320.0))
        );
    }

    #[test]
    fn adaptive_pacing_speeds_up_for_large_queues() {
        let small = pacing_scale(1, 1.0);
        let medium = pacing_scale(8, 1.0);
        let large = pacing_scale(30, 1.0);
        assert!(medium < small);
        assert!(large < medium);
        assert!(pacing_scale(1, 2.0) < small);
    }

    #[test]
    fn agent_color_parsing_and_theme_border_contrast() {
        assert_eq!(parse_agent_color("pink"), Some(Color::rgb8(244, 107, 163)));
        assert_eq!(parse_agent_color("Blue"), Some(Color::rgb8(56, 189, 248)));
        assert_eq!(parse_agent_color("teal"), Some(Color::rgb8(45, 212, 191)));
        assert_eq!(
            parse_agent_color("#f46ba3"),
            Some(Color::rgb8(244, 107, 163))
        );
        assert_eq!(
            parse_agent_color("38bdf8"),
            Some(Color::rgb8(56, 189, 248))
        );
        assert_eq!(parse_agent_color("not-a-color"), None);
        assert_eq!(parse_agent_color("   "), None);

        // Semi-transparent hex input is forced opaque.
        assert_eq!(parse_agent_color("#f46ba380").unwrap().a, 1.0);

        // Theme-driven border: white on Light, black on Dark.
        assert_eq!(
            cursor_border_color(&Theme::duckx_light()),
            Color::rgb8(255, 255, 255)
        );
        assert_eq!(
            cursor_border_color(&Theme::duckx_dark()),
            Color::rgb8(0, 0, 0)
        );

        // Badge text contrast chooses white for dark fills and dark ink for bright fills.
        assert_eq!(
            cursor_badge_text_color(Color::rgb8(30, 58, 138)),
            Color::rgb8(255, 255, 255)
        );
        assert_eq!(
            cursor_badge_text_color(Color::rgb8(250, 204, 21)),
            Color::rgb8(17, 24, 39)
        );
    }

    #[test]
    fn floating_drag_shadows_match_palette_preview_contract() {
        for theme in [Theme::duckx_light(), Theme::duckx_dark()] {
            let shadows = floating_drag_shadows(&theme);
            assert_eq!(shadows.len(), 2);
            assert_eq!(shadows[1].offset, point(px(0.0), px(3.0)));
            assert_eq!(shadows[1].blur_radius, px(8.0));
            let expected_alpha = (theme.panel_shadow_opacity * 1.6).clamp(0.12, 0.35);
            assert!((shadows[1].color.a - expected_alpha).abs() < 1e-5);
        }

        let mut flat_theme = Theme::duckx_light();
        flat_theme.panel_shadow_opacity = 0.0;
        assert!(floating_drag_shadows(&flat_theme).is_empty());
    }

    #[test]
    fn compose_cursor_shadow_bgra_pads_offsets_and_stays_black() {
        let size = 16u32;
        let mut alpha = vec![0.0f32; (size * size) as usize];
        for y in 6..10 {
            for x in 6..10 {
                alpha[y * size as usize + x] = 1.0;
            }
        }

        assert!(compose_cursor_shadow_bgra(&alpha, size, &[]).is_none());

        let shadows = floating_drag_shadows(&Theme::duckx_dark());
        let (pad, w, h, bgra) =
            compose_cursor_shadow_bgra(&alpha, size, &shadows).expect("shadow buffer");
        assert!(pad >= 4);
        assert_eq!(w, size + 2 * pad);
        assert_eq!(h, size + 2 * pad);
        assert_eq!(bgra.len(), (w * h * 4) as usize);

        for px in bgra.as_chunks::<4>().0 {
            assert_eq!(px[0], 0);
            assert_eq!(px[1], 0);
            assert_eq!(px[2], 0);
        }

        // Peak alpha should sit below the centered source block due to positive y offsets.
        let mut peak_a = 0u8;
        let mut peak_y = 0u32;
        for y in 0..h {
            for x in 0..w {
                let a = bgra[((y * w + x) * 4 + 3) as usize];
                if a > peak_a {
                    peak_a = a;
                    peak_y = y;
                }
            }
        }
        assert!(peak_a > 0);
        let source_center_y = pad + 8;
        assert!(peak_y >= source_center_y);

        // Outer border pixels remain unclipped (zero or near-zero alpha).
        for x in 0..w {
            assert!(bgra[(x * 4 + 3) as usize] <= 1);
            assert!(bgra[(((h - 1) * w + x) * 4 + 3) as usize] <= 1);
        }
        for y in 0..h {
            assert!(bgra[(y * w * 4 + 3) as usize] <= 1);
            assert!(bgra[((y * w + (w - 1)) * 4 + 3) as usize] <= 1);
        }
    }

    #[test]
    fn pointer2_filled_icon_asset_loads_and_parses() {
        let path = Icon::asset_path("pointer-2", IconVariant::Filled);
        let bytes = FilesystemAssets::discover()
            .load(&path)
            .expect("asset load ok")
            .expect("pointer-2 filled svg present");
        let tree = duckx_render::parse_svg_tree(&bytes).expect("valid SVG");
        assert!(tree.size().width() > 0.0);
        assert!(tree.size().height() > 0.0);
    }
}
