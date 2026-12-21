//! Motion foundation: easing curves, critically-damped spring presets, token-driven
//! animation builders, enter-surface helper, and OS reduced-motion integration
//! (DESIGN.md §10, §11).

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, IntoElement, SharedString,
    SpringAnimation, SpringConfig, SpringTarget, Styled, Task, Window, div, px,
};
use gpui_duckx_theme::{MotionDuration, MotionPreference, Theme};

/// Default slide offset (in logical pixels) for subtle surface enter motion.
pub const DEFAULT_SLIDE_DISTANCE_PX: f32 = 6.0;

/// Direction of travel while a surface enters via [`with_enter_motion`].
///
/// For example, [`SlideDirection::Up`] starts slightly below (`+distance` Y) and
/// settles upward to `0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SlideDirection {
    #[default]
    None,
    Up,
    Down,
    Left,
    Right,
}

impl SlideDirection {
    pub const ALL: [SlideDirection; 5] = [
        SlideDirection::None,
        SlideDirection::Up,
        SlideDirection::Down,
        SlideDirection::Left,
        SlideDirection::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SlideDirection::None => "None",
            SlideDirection::Up => "Up",
            SlideDirection::Down => "Down",
            SlideDirection::Left => "Left",
            SlideDirection::Right => "Right",
        }
    }

    pub fn index(self) -> usize {
        match self {
            SlideDirection::None => 0,
            SlideDirection::Up => 1,
            SlideDirection::Down => 2,
            SlideDirection::Left => 3,
            SlideDirection::Right => 4,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// Near-critically-damped spring presets aligned with Duckx's quiet, precise motion
/// personality (DESIGN.md §1, §11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpringPreset {
    /// Crisp micro-interactions (switches, toggles, indicators).
    Snappy,
    /// Balanced chrome motion (popovers, floating bars, layout shifts).
    #[default]
    Smooth,
    /// Calm larger surfaces (modals, side panels).
    Gentle,
}

impl SpringPreset {
    pub const ALL: [SpringPreset; 3] = [
        SpringPreset::Snappy,
        SpringPreset::Smooth,
        SpringPreset::Gentle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SpringPreset::Snappy => "Snappy",
            SpringPreset::Smooth => "Smooth",
            SpringPreset::Gentle => "Gentle",
        }
    }

    /// Returns the physical damped harmonic oscillator parameters.
    pub const fn config(self) -> SpringConfig {
        match self {
            SpringPreset::Snappy => SpringConfig::new(520.0, 44.0, 1.0),
            SpringPreset::Smooth => SpringConfig::new(320.0, 34.0, 1.0),
            SpringPreset::Gentle => SpringConfig::new(200.0, 27.0, 1.0),
        }
    }

    /// Builds a GPUI [`SpringAnimation`] targeting `target`.
    pub fn animation<T: SpringTarget>(self, target: T) -> SpringAnimation<T> {
        SpringAnimation::new(self.config()).to(target)
    }
}

/// Returns `true` when the operating system requests reduced UI animations.
///
/// On Windows this reads `SPI_GETCLIENTAREAANIMATION` via `SystemParametersInfoW`.
/// Other platforms currently return `false` until native bridges are added.
pub fn system_prefers_reduced_motion() -> bool {
    #[cfg(windows)]
    {
        windows::prefers_reduced_motion()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Resolves `preference` against [`system_prefers_reduced_motion`], updates GPUI's
/// global `App::set_reduce_motion`, and returns the effective reduced-motion flag.
pub fn apply_motion_preference(cx: &mut App, preference: MotionPreference) -> bool {
    let reduced = preference.resolve(system_prefers_reduced_motion());
    cx.set_reduce_motion(reduced);
    reduced
}

/// Syncs GPUI's global reduced-motion flag with the operating system setting.
pub fn sync_system_motion_preference(cx: &mut App) -> bool {
    apply_motion_preference(cx, MotionPreference::System)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    pub(super) fn prefers_reduced_motion() -> bool {
        let mut enabled: i32 = 1;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        };
        ok != 0 && enabled == 0
    }
}

/// Cubic ease-out (`0..=1` clamped input). Recommended for enter transitions.
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Cubic ease-in (`0..=1` clamped input). Recommended for exit transitions.
pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Symmetric cubic ease-in-out (`0..=1` clamped input).
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Quartic ease-out (`0..=1` clamped input) for brisk deceleration.
pub fn ease_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// Reads the sanitized [`Duration`] for `tier` from `theme.motion`.
pub fn motion_duration(theme: &Theme, tier: MotionDuration) -> Duration {
    theme.motion.duration(tier)
}

/// Builds a oneshot enter [`Animation`] using `theme.motion` and [`ease_out_cubic`].
pub fn enter_animation(theme: &Theme, tier: MotionDuration) -> Animation {
    Animation::new(motion_duration(theme, tier)).with_easing(ease_out_cubic)
}

/// Builds a oneshot exit [`Animation`] using `theme.motion` and [`ease_in_cubic`].
pub fn exit_animation(theme: &Theme, tier: MotionDuration) -> Animation {
    Animation::new(motion_duration(theme, tier)).with_easing(ease_in_cubic)
}

/// Builds a phase-locked looping [`Animation`] capped at 60 FPS so ambient
/// progress/spinner animations stay consistent without over-scheduling high-Hz panels.
pub fn synced_loop_animation(duration: Duration) -> Animation {
    Animation::new(duration).repeat_synced().with_max_fps(60.0)
}

/// Computes the `(dx, dy)` relative offset in logical pixels for an entering surface
/// at normalized `progress` (`0.0` = start offset, `1.0` = settled at `(0, 0)`).
pub fn enter_slide_offset(direction: SlideDirection, distance_px: f32, progress: f32) -> (f32, f32) {
    let dist = if distance_px.is_finite() {
        distance_px
    } else {
        0.0
    };
    let remaining = (1.0 - progress.clamp(0.0, 1.0)) * dist;
    match direction {
        SlideDirection::None => (0.0, 0.0),
        SlideDirection::Up => (0.0, remaining),
        SlideDirection::Down => (0.0, -remaining),
        SlideDirection::Left => (remaining, 0.0),
        SlideDirection::Right => (-remaining, 0.0),
    }
}

/// Wraps `element` in a subtle fade + relative slide enter animation driven by `theme.motion`.
///
/// Relative offsets (`left` / `top`) do not disturb sibling flex layout. When GPUI
/// reduced motion is active, `with_animation` immediately renders the settled end
/// state (`opacity = 1.0`, offset = `(0, 0)`) without scheduling frames.
pub fn with_enter_motion(
    element: impl IntoElement,
    id: impl Into<ElementId>,
    theme: &Theme,
    tier: MotionDuration,
    slide: SlideDirection,
) -> AnyElement {
    div()
        .relative()
        .child(element)
        .with_animation(id, enter_animation(theme, tier), move |el, t| {
            let (dx, dy) = enter_slide_offset(slide, DEFAULT_SLIDE_DISTANCE_PX, t);
            let mut el = el.opacity(t.clamp(0.0, 1.0));
            if dx != 0.0 {
                el = el.left(px(dx));
            }
            if dy != 0.0 {
                el = el.top(px(dy));
            }
            el
        })
        .into_any_element()
}

/// Lifecycle phase for an element that remains mounted during its exit animation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresencePhase {
    #[default]
    Hidden,
    Entering {
        epoch: usize,
    },
    Exiting {
        epoch: usize,
    },
}

impl PresencePhase {
    pub fn is_visible(self) -> bool {
        !matches!(self, PresencePhase::Hidden)
    }

    pub fn is_entering(self) -> bool {
        matches!(self, PresencePhase::Entering { .. })
    }

    pub fn is_exiting(self) -> bool {
        matches!(self, PresencePhase::Exiting { .. })
    }

    pub fn epoch(self) -> usize {
        match self {
            PresencePhase::Hidden => 0,
            PresencePhase::Entering { epoch } | PresencePhase::Exiting { epoch } => epoch,
        }
    }
}

/// Advances a [`PresencePhase`] toward `open`.
/// Returns `(next_phase, should_schedule_exit_timer)`.
pub fn step_presence_phase(
    current: PresencePhase,
    open: bool,
    reduce_motion: bool,
    exit_duration: Duration,
    next_epoch: usize,
) -> (PresencePhase, bool) {
    if open {
        match current {
            PresencePhase::Entering { .. } => (current, false),
            PresencePhase::Hidden | PresencePhase::Exiting { .. } => {
                (PresencePhase::Entering { epoch: next_epoch }, false)
            }
        }
    } else {
        match current {
            PresencePhase::Hidden | PresencePhase::Exiting { .. } => (current, false),
            PresencePhase::Entering { .. } => {
                if reduce_motion || exit_duration.is_zero() {
                    (PresencePhase::Hidden, false)
                } else {
                    (PresencePhase::Exiting { epoch: next_epoch }, true)
                }
            }
        }
    }
}

struct PresenceState {
    phase: PresencePhase,
    epoch: usize,
    exit_task: Option<Task<()>>,
}

impl PresenceState {
    fn initial(open: bool) -> Self {
        if open {
            Self {
                phase: PresencePhase::Entering { epoch: 1 },
                epoch: 1,
                exit_task: None,
            }
        } else {
            Self {
                phase: PresencePhase::Hidden,
                epoch: 0,
                exit_task: None,
            }
        }
    }
}

/// Tracks enter/exit mount lifetime for a keyed element so it stays mounted
/// during its exit transition before returning to [`PresencePhase::Hidden`].
pub fn use_presence(
    id: impl Into<SharedString>,
    open: bool,
    exit_duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> PresencePhase {
    let key = id.into();
    let state = window.use_keyed_state(key, cx, |_, _| PresenceState::initial(open));
    let (current_phase, current_epoch) = {
        let s = state.read(cx);
        (s.phase, s.epoch)
    };
    let (next_phase, schedule_exit) = step_presence_phase(
        current_phase,
        open,
        cx.reduce_motion(),
        exit_duration,
        current_epoch.wrapping_add(1),
    );
    if next_phase != current_phase {
        let task = if schedule_exit {
            let exit_epoch = next_phase.epoch();
            let weak = state.downgrade();
            let view = window.current_view();
            Some(window.spawn(cx, async move |cx| {
                cx.background_executor().timer(exit_duration).await;
                let _ = cx.update(|_, cx| {
                    let _ = weak.update(cx, |s, cx| {
                        if s.phase == (PresencePhase::Exiting { epoch: exit_epoch }) {
                            s.phase = PresencePhase::Hidden;
                            s.exit_task = None;
                            cx.notify();
                        }
                    });
                    cx.notify(view);
                });
            }))
        } else {
            None
        };
        state.update(cx, |s, _| {
            s.phase = next_phase;
            s.epoch = next_phase.epoch().max(s.epoch);
            s.exit_task = task;
        });
    }
    next_phase
}

/// Wraps `element` in a subtle fade-out + relative slide exit animation driven by `theme.motion`.
pub fn with_exit_motion(
    element: impl IntoElement,
    id: impl Into<ElementId>,
    theme: &Theme,
    tier: MotionDuration,
    slide: SlideDirection,
) -> AnyElement {
    div()
        .relative()
        .child(element)
        .with_animation(id, exit_animation(theme, tier), move |el, t| {
            let p = 1.0 - t.clamp(0.0, 1.0);
            let (dx, dy) = enter_slide_offset(slide, DEFAULT_SLIDE_DISTANCE_PX, p);
            let mut el = el.opacity(p);
            if dx != 0.0 {
                el = el.left(px(dx));
            }
            if dy != 0.0 {
                el = el.top(px(dy));
            }
            el
        })
        .into_any_element()
}

/// Applies enter or exit motion based on `phase`, returning an empty `div()` when hidden.
pub fn with_presence_motion(
    element: impl IntoElement,
    id: impl Into<SharedString>,
    phase: PresencePhase,
    theme: &Theme,
    enter_tier: MotionDuration,
    exit_tier: MotionDuration,
    slide: SlideDirection,
) -> AnyElement {
    match phase {
        PresencePhase::Hidden => div().into_any_element(),
        PresencePhase::Entering { epoch } => with_enter_motion(
            element,
            SharedString::from(format!("{}-in-{epoch}", id.into())),
            theme,
            enter_tier,
            slide,
        ),
        PresencePhase::Exiting { epoch } => with_exit_motion(
            element,
            SharedString::from(format!("{}-out-{epoch}", id.into())),
            theme,
            exit_tier,
            slide,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_hit_endpoints_and_are_monotonic() {
        type CurveEntry = (&'static str, fn(f32) -> f32);
        let curves: [CurveEntry; 4] = [
            ("ease_out_cubic", ease_out_cubic),
            ("ease_in_cubic", ease_in_cubic),
            ("ease_in_out_cubic", ease_in_out_cubic),
            ("ease_out_quart", ease_out_quart),
        ];

        for (name, f) in curves {
            assert_eq!(f(-1.0), 0.0, "{name} should clamp below 0");
            assert_eq!(f(0.0), 0.0, "{name} at 0");
            assert_eq!(f(1.0), 1.0, "{name} at 1");
            assert_eq!(f(2.0), 1.0, "{name} should clamp above 1");

            let mut prev = f(0.0);
            for i in 1..=20 {
                let t = i as f32 / 20.0;
                let v = f(t);
                assert!(v >= prev - 1e-6, "{name} not monotonic at t={t}: {v} < {prev}");
                prev = v;
            }
        }

        // Characteristic curve shapes at midpoint
        assert!(ease_out_cubic(0.5) > 0.5);
        assert!(ease_in_cubic(0.5) < 0.5);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-5);
        assert!(ease_out_quart(0.5) > ease_out_cubic(0.5));
    }

    #[test]
    fn enter_slide_offset_covers_all_directions() {
        let d = 6.0;
        assert_eq!(enter_slide_offset(SlideDirection::None, d, 0.0), (0.0, 0.0));
        assert_eq!(enter_slide_offset(SlideDirection::Up, d, 0.0), (0.0, 6.0));
        assert_eq!(enter_slide_offset(SlideDirection::Up, d, 0.5), (0.0, 3.0));
        assert_eq!(enter_slide_offset(SlideDirection::Up, d, 1.0), (0.0, 0.0));
        assert_eq!(enter_slide_offset(SlideDirection::Down, d, 0.0), (0.0, -6.0));
        assert_eq!(enter_slide_offset(SlideDirection::Down, d, 0.5), (0.0, -3.0));
        assert_eq!(enter_slide_offset(SlideDirection::Left, d, 0.0), (6.0, 0.0));
        assert_eq!(enter_slide_offset(SlideDirection::Right, d, 0.0), (-6.0, 0.0));
        assert_eq!(enter_slide_offset(SlideDirection::Right, d, 1.0), (0.0, 0.0));
        assert_eq!(
            enter_slide_offset(SlideDirection::Up, f32::NAN, 0.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn spring_presets_are_near_critically_damped() {
        for preset in SpringPreset::ALL {
            let (_, zeta) = preset.config().canonical();
            assert!(
                (0.90..=1.0).contains(&zeta),
                "{preset:?} damping ratio {zeta} should be in 0.90..=1.0"
            );
        }
    }

    #[test]
    fn animation_builders_use_theme_motion_tokens() {
        let theme = Theme::duckx_light();

        let enter = enter_animation(&theme, MotionDuration::Base);
        assert_eq!(enter.duration, Duration::from_millis(180));
        assert!(enter.oneshot);
        assert!(!enter.synced);

        let exit = exit_animation(&theme, MotionDuration::Fast);
        assert_eq!(exit.duration, Duration::from_millis(120));
        assert!(exit.oneshot);

        let looped = synced_loop_animation(Duration::from_millis(1200));
        assert_eq!(looped.duration, Duration::from_millis(1200));
        assert!(!looped.oneshot);
        assert!(looped.synced);
        assert_eq!(looped.max_fps, Some(60.0));
    }

    #[test]
    fn step_presence_phase_handles_open_close_reopen_and_reduce_motion() {
        let dur = Duration::from_millis(120);

        // Hidden stays hidden when closed
        assert_eq!(
            step_presence_phase(PresencePhase::Hidden, false, false, dur, 1),
            (PresencePhase::Hidden, false)
        );
        // Hidden -> open starts entering
        let (entering, sched) = step_presence_phase(PresencePhase::Hidden, true, false, dur, 1);
        assert_eq!(entering, PresencePhase::Entering { epoch: 1 });
        assert!(entering.is_visible() && entering.is_entering() && !entering.is_exiting());
        assert!(!sched);

        // Staying open keeps same epoch
        assert_eq!(
            step_presence_phase(entering, true, false, dur, 2),
            (entering, false)
        );

        // Close schedules exit with new epoch
        let (exiting, sched) = step_presence_phase(entering, false, false, dur, 2);
        assert_eq!(exiting, PresencePhase::Exiting { epoch: 2 });
        assert!(exiting.is_visible() && exiting.is_exiting() && !exiting.is_entering());
        assert!(sched);

        // Staying closed while exiting does not reschedule
        assert_eq!(
            step_presence_phase(exiting, false, false, dur, 3),
            (exiting, false)
        );

        // Reopen mid-exit switches back to Entering with new epoch
        let (reopened, sched) = step_presence_phase(exiting, true, false, dur, 3);
        assert_eq!(reopened, PresencePhase::Entering { epoch: 3 });
        assert!(!sched);

        // Reduced motion skips exit animation
        assert_eq!(
            step_presence_phase(reopened, false, true, dur, 4),
            (PresencePhase::Hidden, false)
        );

        // Zero duration skips exit animation
        assert_eq!(
            step_presence_phase(reopened, false, false, Duration::ZERO, 4),
            (PresencePhase::Hidden, false)
        );
    }
}
