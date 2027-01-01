//! Every animation timing in the app: how long each motion runs, its easing curve or spring, how
//! far it travels and how it staggers. Views, the shell, models and the other theme files take
//! these names and never write a duration, easing or spring of their own; a new motion adds its
//! timing here first (`design_rules_tests` checks it). Whether motion runs at all is
//! [`motion_allowed`].

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{Animation, App, Pixels, px};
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
/// How long a panel at the window's edge (the app sidebar, a conversation's details) takes to
/// slide in or out: a little over [`MOTION_PANEL`], since it moves a whole column of the page.
pub const SIDEBAR_SLIDE: Duration = Duration::from_millis(240);

/// A bot's cursor on a file glides to a new spot in this long, easing out
/// ([`ease_out_cubic`]).
pub const CURSOR_GLIDE: Duration = Duration::from_millis(280);
/// A finished bot's cursor fades out in this long.
pub const CURSOR_FADE: Duration = Duration::from_millis(280);

/// How often the small faces of bots at work are drawn: they may move for hours, and every frame
/// has the window around them drawn again, so they do not follow the display's own rate.
pub const FACE_FRAME: Duration = Duration::from_millis(33);

/// How long after `now` the next [`FACE_FRAME`] is due. All faces share one beat, so the window is
/// drawn once for all of them.
pub fn next_face_frame(now: Instant) -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = *START.get_or_init(|| now);
    let gone = now.saturating_duration_since(start).as_nanos() % FACE_FRAME.as_nanos();
    FACE_FRAME.saturating_sub(Duration::from_nanos(gone as u64))
}

/// How a new transcript row enters: its height opens and it lifts `rise` px into place over
/// `duration`, solid after `fade_share` of the way, so it is readable before
/// it finishes opening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowEnter {
    pub duration: Duration,
    pub rise: f32,
    pub fade_share: f32,
}

/// Start gently while the transcript measures the incoming row, then coast to rest.
pub fn send_progress(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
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
/// Natural pause after the user sends a message before showing the bot's working status, so the
/// reply feels read rather than reflexively triggered.
pub const BOT_STATUS_DELAY: Duration = Duration::from_millis(850);

/// One left-to-right pass, including the fades beyond both ends of the text.
pub fn activity_sweep() -> Animation {
    Animation::new(Duration::from_millis(1750)).repeat_synced()
}

pub(super) fn sweep_center(t: f32) -> f32 {
    1.6 * t - 0.3
}

pub(super) fn sweep_light(center: f32, x: f32) -> f32 {
    let distance = ((x - center).abs() / 0.3).min(1.0);
    (1.0 - distance * distance).powi(2)
}

/// One full wave across the three thinking dots.
pub const THINKING_DOTS_CYCLE: Duration = Duration::from_millis(1200);

/// Synced looping cycle for [`super::thinking_dots`] so multiple thinking bots share one frame beat.
pub fn thinking_dots_cycle() -> Animation {
    Animation::new(THINKING_DOTS_CYCLE).repeat_synced()
}

/// Smooth pulse opacity in `[0.30, 1.0]` for dot `index` (`0..3`) at cycle progress `t`.
pub(super) fn thinking_dot_opacity(t: f32, index: usize) -> f32 {
    const MIN: f32 = 0.30;
    const STAGGER: f32 = 0.18;
    const PULSE_WINDOW: f32 = 0.55;
    let phase = (t - index as f32 * STAGGER).rem_euclid(1.0);
    if phase < PULSE_WINDOW {
        let wave = 0.5 - 0.5 * (phase / PULSE_WINDOW * std::f32::consts::TAU).cos();
        MIN + (1.0 - MIN) * wave
    } else {
        MIN
    }
}

/// One breath of a loading skeleton, from full to [`SKELETON_PULSE_LOW`] and back: slow, so a
/// page that waits reads as waiting rather than alarmed.
pub const SKELETON_PULSE: Duration = Duration::from_millis(1600);
/// The faintest a skeleton gets in its breath.
pub const SKELETON_PULSE_LOW: f32 = 0.5;

/// A skeleton's breath ([`SKELETON_PULSE`]), looping until its data arrives; the value is the
/// opacity.
pub fn skeleton_pulse() -> Animation {
    Animation::new(SKELETON_PULSE)
        .repeat()
        .with_easing(gpui::pulsating_between(SKELETON_PULSE_LOW, 1.0))
}

/// An ease-out transition over `duration`: every state change that isn't a spring.
pub fn ease_out(duration: Duration) -> Transition {
    Transition::new(duration).easing(Easing::EaseOut)
}

/// Pointer feedback on controls (hover, press): [`MOTION_FAST`] ease-out.
pub fn interaction_policy() -> Transition {
    ease_out(MOTION_FAST)
}

/// A mark that moves to the new choice instead of jumping (a segmented control's thumb).
pub fn choice_slide() -> Transition {
    Transition::new(MOTION_PANEL).easing(motion_tokens().easing_move)
}

/// A part that opens under its row and closes back into it, over [`MOTION_PANEL`].
pub fn part_reveal() -> Transition {
    Transition::new(MOTION_PANEL).easing(motion_tokens().easing_enter)
}

/// A panel that slides in from the page's edge, on the sidebar's time and curve.
pub fn panel_slide() -> Transition {
    Transition::new(SIDEBAR_SLIDE).easing(motion_tokens().easing_move)
}

/// No motion: what has nothing to follow yet is in its place.
pub fn at_once() -> Transition {
    ease_out(Duration::ZERO)
}

/// How long the menu bar panel takes to unfold from its icon, and to fold back into it.
const UNFOLD: Duration = Duration::from_millis(340);
const FOLD: Duration = Duration::from_millis(200);
/// Nothing of the folded panel is left on the screen: [`FOLD`] and the last frames on their way.
pub const FOLDED: Duration = Duration::from_millis(300);
/// How soon its text is gone, before the sheet closes over it.
const FOLD_TEXT: Duration = Duration::from_millis(70);

/// The menu bar panel comes out of its icon fast and settles softly. It leaves quicker than it
/// came, slowly at first, while its text goes ([`panel_text`]).
pub fn panel_unfold(open: bool) -> Transition {
    if open {
        Transition::new(UNFOLD).ease(ease_out_quart)
    } else {
        Transition::new(FOLD).easing(Easing::EaseIn)
    }
}

/// The text on the menu bar panel comes in while the sheet still unfolds, so that the sheet is
/// never seen empty.
pub fn panel_text(open: bool) -> Transition {
    if open {
        ease_out(MOTION_PANEL)
    } else {
        ease_out(FOLD_TEXT)
    }
}

/// A popover built in a view fades in and drops [`POPOVER_TRAVEL`] over [`MOTION_FAST`].
pub fn popover_entrance() -> Animation {
    Animation::new(MOTION_FAST).with_easing(gpui::ease_out_quint())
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
/// layer mid-way) and never while the system asks to reduce motion. Unit tests that draw a
/// window need the screenshot build too, and step through the motion on the test clock.
pub fn motion_allowed(cx: &App) -> bool {
    (cfg!(test) || !cfg!(feature = "visual-snapshot")) && !cx.reduce_motion()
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
    if cfg!(all(feature = "visual-snapshot", not(test))) {
        DialogEntrance::None
    } else {
        DialogEntrance::FadeSlide
    }
}
