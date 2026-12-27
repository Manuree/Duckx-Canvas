//! Debounced, re-entrancy-guarded `SessionEvent` hook dispatcher (Task 8).
//!
//! Filters incoming [`SessionEventDto`] payloads against registered
//! [`PluginEventHookSchema`] subscriptions, coalesces bursts within each hook's
//! `debounce_ms` window, and guards against infinite feedback loops when hook-emitted
//! commands mutate the [`duckx_core::Session`].

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use duckx_core::SessionEventDto;

use super::manifest::PluginEventHookSchema;

/// Ready-to-dispatch batch for one subscribed event hook.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingHookDispatch {
    pub hook_id: String,
    pub events: Vec<SessionEventDto>,
}

struct HookBucket {
    debounce: Duration,
    first_queued_at: Option<Instant>,
    events: Vec<SessionEventDto>,
}

/// Rust-side filter, debounce coalescer, and re-entrancy guard for `addon.on_event(...)`.
#[derive(Default)]
pub struct EventHookDispatcher {
    hooks: Vec<PluginEventHookSchema>,
    buckets: HashMap<String, HookBucket>,
    /// True while commands emitted by a hook are being applied to the session.
    suppress_depth: usize,
}

impl EventHookDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the active hook subscriptions and drops buckets for removed hooks.
    pub fn set_hooks(&mut self, hooks: Vec<PluginEventHookSchema>) {
        let alive: HashSet<String> = hooks.iter().map(|h| h.id.clone()).collect();
        self.buckets.retain(|id, _| alive.contains(id));
        self.hooks = hooks;
    }

    pub fn has_hooks(&self) -> bool {
        !self.hooks.is_empty()
    }

    pub fn hooks(&self) -> &[PluginEventHookSchema] {
        &self.hooks
    }

    /// Enters a re-entrancy guard so events caused by applying hook commands are ignored.
    pub fn begin_apply_commands(&mut self) {
        self.suppress_depth += 1;
    }

    /// Exits a re-entrancy guard entered by [`Self::begin_apply_commands`].
    pub fn end_apply_commands(&mut self) {
        self.suppress_depth = self.suppress_depth.saturating_sub(1);
    }

    pub fn is_suppressed(&self) -> bool {
        self.suppress_depth > 0
    }

    /// Clears all pending debounced event batches (e.g. on document switch).
    pub fn reset_pending(&mut self) {
        self.buckets.clear();
        self.suppress_depth = 0;
    }

    /// Queues incoming events for every matching hook (no-op while suppressed).
    pub fn push_events(&mut self, events: &[SessionEventDto], now: Instant) {
        if self.suppress_depth > 0 || self.hooks.is_empty() || events.is_empty() {
            return;
        }
        for hook in &self.hooks {
            for ev in events {
                if !hook.matches(&ev.kind) {
                    continue;
                }
                let debounce = Duration::from_millis(hook.debounce_ms.clamp(16, 5000) as u64);
                let bucket = self.buckets.entry(hook.id.clone()).or_insert_with(|| HookBucket {
                    debounce,
                    first_queued_at: None,
                    events: Vec::new(),
                });
                bucket.debounce = debounce;
                if bucket.first_queued_at.is_none() {
                    bucket.first_queued_at = Some(now);
                }
                bucket.events.push(ev.clone());
            }
        }
    }

    /// Drains all hooks whose debounce window has elapsed as of `now`.
    pub fn take_ready(&mut self, now: Instant) -> Vec<PendingHookDispatch> {
        let mut ready = Vec::new();
        for (hook_id, bucket) in &mut self.buckets {
            if let Some(first) = bucket.first_queued_at
                && !bucket.events.is_empty()
                && now.duration_since(first) >= bucket.debounce
            {
                bucket.first_queued_at = None;
                ready.push(PendingHookDispatch {
                    hook_id: hook_id.clone(),
                    events: std::mem::take(&mut bucket.events),
                });
            }
        }
        ready
    }

    /// Immediately drains all pending hooks regardless of debounce (used by CLI/MCP).
    pub fn flush_all(&mut self) -> Vec<PendingHookDispatch> {
        let mut ready = Vec::new();
        for (hook_id, bucket) in &mut self.buckets {
            if !bucket.events.is_empty() {
                bucket.first_queued_at = None;
                ready.push(PendingHookDispatch {
                    hook_id: hook_id.clone(),
                    events: std::mem::take(&mut bucket.events),
                });
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hook(id: &str, events: &[&str], debounce_ms: u32) -> PluginEventHookSchema {
        PluginEventHookSchema {
            id: id.to_string(),
            plugin_id: "test.plugin".to_string(),
            events: events.iter().map(|s| s.to_string()).collect(),
            debounce_ms,
        }
    }

    #[test]
    fn dispatcher_filters_debounces_and_guards_reentrancy() {
        let mut disp = EventHookDispatcher::new();
        disp.set_hooks(vec![sample_hook("h1", &["committed"], 100)]);

        let t0 = Instant::now();
        let sel_ev = SessionEventDto {
            kind: "selection_changed".to_string(),
            edit_kind: None,
            epoch: None,
            affected_keys: Vec::new(),
            selected_keys: vec!["k1".to_string()],
        };
        let commit_ev = SessionEventDto {
            kind: "committed".to_string(),
            edit_kind: Some("AddObject".to_string()),
            epoch: Some(1),
            affected_keys: vec!["k1".to_string()],
            selected_keys: Vec::new(),
        };

        disp.push_events(&[sel_ev, commit_ev.clone()], t0);
        assert!(disp.take_ready(t0 + Duration::from_millis(50)).is_empty());

        disp.push_events(&[commit_ev.clone()], t0 + Duration::from_millis(60));
        let ready = disp.take_ready(t0 + Duration::from_millis(120));
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].hook_id, "h1");
        assert_eq!(ready[0].events.len(), 2);

        disp.begin_apply_commands();
        disp.push_events(&[commit_ev], t0 + Duration::from_millis(130));
        disp.end_apply_commands();
        assert!(disp.flush_all().is_empty());
    }

    #[test]
    fn python_worker_executes_event_hook_and_returns_commands() {
        let Ok(interp) = crate::plugins::detect_python(None) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("duckx-hook-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugins_dir = dir.join("plugins");
        let runtime_dir = dir.join("runtime");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::write(
            plugins_dir.join("hook_addon.py"),
            r#"
import duckx

duckx_info = {"id": "test.hook_addon", "name": "Hook Addon", "version": (1, 0, 0)}

def main(addon: duckx.Addon):
    @addon.on_event("committed", debounce_ms=20, id="test.on_commit")
    def on_commit(ctx: duckx.Context, events=None):
        n = len(events or [])
        ctx.add_text(f"hook:{n}", name="HookBadge")
        return {"handled": n}
"#,
        )
        .unwrap();

        let cfg = crate::plugins::PluginConfig::default();
        let plugins = crate::plugins::discover_plugins(&plugins_dir, &cfg);
        let mut worker =
            crate::plugins::PythonWorker::start_with_dirs(&interp, &runtime_dir, &models_dir, 1)
                .unwrap();
        let sync = worker
            .sync_plugins(&plugins, &models_dir, &std::collections::BTreeMap::new(), 1)
            .unwrap();
        assert!(sync.errors.is_empty(), "errors: {:?}", sync.errors);
        assert_eq!(sync.event_hooks.len(), 1);
        assert_eq!(sync.event_hooks[0].id, "test.on_commit");

        let mut disp = EventHookDispatcher::new();
        disp.set_hooks(sync.event_hooks);
        let ev = SessionEventDto {
            kind: "committed".to_string(),
            edit_kind: Some("AddObject".to_string()),
            epoch: Some(1),
            affected_keys: vec!["k_a".to_string()],
            selected_keys: Vec::new(),
        };
        disp.push_events(&[ev.clone()], Instant::now());
        let batches = disp.flush_all();
        assert_eq!(batches.len(), 1);

        let session = duckx_core::Session::new(duckx_core::Vec2::new(800.0, 600.0));
        let snap = duckx_core::build_session_snapshot(&session, true);
        let res = worker
            .execute_event_hook(&batches[0].hook_id, &batches[0].events, snap, None, |_| {})
            .unwrap();
        worker.shutdown();

        assert_eq!(res.outputs["handled"], 1);
        assert_eq!(res.commands.len(), 1);

        disp.begin_apply_commands();
        disp.push_events(&[ev], Instant::now());
        disp.end_apply_commands();
        assert!(disp.flush_all().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
