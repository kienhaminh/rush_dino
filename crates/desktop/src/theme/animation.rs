//! Every animation timing in the app: how long each motion runs, its easing curve or spring, how
//! far it travels and how it staggers. Views, the shell, models and the other theme files take
//! these names and never write a duration, easing or spring of their own; a new motion adds its
//! timing here first (`design_rules_tests` checks it). Whether motion runs at all is
//! [`motion_allowed`].

use std::time::Duration;

use gpui::{Animation, App, Pixels, SpringConfig, px};
use gpui_base::motion::Transition;
use gpui_base::{Easing, Spring};
use gpui_component::{MotionTokens, dialog::DialogEntrance};

use super::ROOT_REM;

/// Ease-out transition ladder: hover, press, switch, tick · panels · sheets.
pub const MOTION_FAST: Duration = Duration::from_millis(150);
pub const MOTION_PANEL: Duration = Duration::from_millis(200);
pub const MOTION_SHEET: Duration = Duration::from_millis(300);
/// How far a dialog settles while it fades in (and rises back while it fades out): enough to
/// read as the layer arriving, short enough to stay calm.
pub const DIALOG_TRAVEL: Pixels = px(12.0);
/// How far a popover built in a view (the model picker) drops while it fades in.
pub const POPOVER_TRAVEL: Pixels = px(6.0);
/// How long the app sidebar takes to slide in or out.
pub const SIDEBAR_SLIDE: Duration = MOTION_PANEL;

/// A bot's cursor on a canvas glides to a new spot in this long, easing out
/// ([`ease_out_cubic`]).
pub const CURSOR_GLIDE: Duration = Duration::from_millis(280);
/// A finished bot's cursor fades out in this long.
pub const CURSOR_FADE: Duration = Duration::from_millis(280);

/// How a new transcript row enters: its height opens and it lifts `rise` px into place over
/// `duration` ([`ease_out_quart`]), solid after `fade_share` of the way, so it is readable before
/// it finishes opening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowEnter {
    pub duration: Duration,
    pub rise: f32,
    pub fade_share: f32,
}

/// The operator's own message rises into the stack.
pub const SENT_MESSAGE_ENTER: RowEnter = RowEnter {
    duration: Duration::from_millis(240),
    rise: 6.0,
    fade_share: 0.45,
};
/// A bot's reply, note, notice or request opens into place.
pub const RECEIVED_MESSAGE_ENTER: RowEnter = RowEnter {
    duration: Duration::from_millis(260),
    rise: 4.0,
    fade_share: 0.6,
};
/// A day divider fades and opens with the message it introduces.
pub const DAY_DIVIDER_ENTER: RowEnter = RowEnter {
    duration: Duration::from_millis(220),
    rise: 0.0,
    fade_share: 1.0,
};
/// How long a new row stays marked as entering: the longest [`RowEnter`] plus slack for the
/// first frame to land.
pub const ROW_ENTER_WINDOW: Duration = Duration::from_millis(600);

/// An ease-out transition over `duration`: every state change that isn't a spring.
pub fn ease_out(duration: Duration) -> Transition {
    Transition::new(duration).easing(Easing::EaseOut)
}

/// Pointer feedback on controls (hover, press): [`MOTION_FAST`] ease-out.
pub fn interaction_policy() -> Transition {
    ease_out(MOTION_FAST)
}

/// A popover built in a view fades in and drops [`POPOVER_TRAVEL`] over [`MOTION_FAST`].
pub fn popover_entrance() -> Animation {
    Animation::new(MOTION_FAST).with_easing(gpui::ease_out_quint())
}

/// The composer's send button morphing between mic and arrow: one spring, so typing that
/// interrupts a deletion keeps its position and speed. Typing pops the arrow in with a little
/// overshoot; clearing the box returns to the mic without one.
pub fn send_button_spring(has_content: bool) -> SpringConfig {
    let damping = if has_content { 42.0 } else { 70.0 };
    SpringConfig::new(1200.0, damping, 1.0)
}

/// One bar of the dictation wave, looping. Each bar's loop is 70ms longer than the one before,
/// so the bars drift apart instead of moving as one.
pub fn dictation_wave(bar: usize) -> Animation {
    Animation::new(Duration::from_millis(900 + bar as u64 * 70)).repeat()
}

/// Ease-out cubic on `t` (`0.0..=1.0`): a bot cursor's glide.
pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Ease-out quartic on `t` (`0.0..=1.0`): a transcript row's entrance.
pub fn ease_out_quart(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv
}

/// `gpui_component` motion on the ease-out ladder and critically damped (bounce-free) springs.
/// Durations the crate hard-codes are listed in `docs/tech-debt.md`.
pub fn motion_tokens() -> MotionTokens {
    let mut motion = MotionTokens::default();
    motion.duration_fast = MOTION_FAST;
    motion.duration_normal = MOTION_PANEL;
    motion.duration_slow = MOTION_SHEET;
    motion.easing_exit = Easing::EaseOut;
    // Checkbox ticks, accordions and sliders.
    motion.spring_control = Spring::new(MOTION_FAST);
    // Switch thumbs and tab indicators travel in pixels; the default spring here overshoots.
    motion.spring_move = Spring::new(MOTION_FAST).with_epsilon(0.1);
    // `distance_short` is the dialog's settle; the crate's 4px read as no motion at all.
    let travel = f32::from(DIALOG_TRAVEL) / f32::from(ROOT_REM);
    motion.distance_short = gpui::rems(travel);
    motion.distance_medium = gpui::rems(travel * 2.0);
    motion
}

/// The sidebar slide's curve at `t` (`0.0..=1.0`): the components' own move easing, so the
/// sidebar moves like a switch thumb.
pub fn sidebar_slide_eased(t: f32) -> f32 {
    motion_tokens()
        .easing_move
        .sample(t.max(0.0))
        .clamp(0.0, 1.0)
}

/// Whether decorative motion runs: never in screenshot builds (a capture must not catch a
/// layer mid-way) and never while the system asks to reduce motion.
pub fn motion_allowed(cx: &App) -> bool {
    !cfg!(feature = "visual-snapshot") && !cx.reduce_motion()
}

/// Follows the system's Reduce Motion setting: GPUI animations, dialogs and the sidebar read
/// `cx.reduce_motion()`. macOS sends no change event GPUI forwards, so the app window re-reads
/// it with Reduce transparency (`vibrancy::refresh`) on every activation.
pub fn sync_reduce_motion(cx: &mut App) {
    cx.set_reduce_motion(system_reduces_motion());
}

#[cfg(target_os = "macos")]
fn system_reduces_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
fn system_reduces_motion() -> bool {
    false
}

/// How dialogs enter and leave: a [`MOTION_PANEL`] ease-out fade with a [`DIALOG_TRAVEL`]
/// settle, skipped under Reduce Motion; none in screenshot builds, so captures never catch a
/// dialog mid-entrance.
pub fn dialog_entrance() -> DialogEntrance {
    if cfg!(feature = "visual-snapshot") {
        DialogEntrance::None
    } else {
        DialogEntrance::FadeSlide
    }
}
