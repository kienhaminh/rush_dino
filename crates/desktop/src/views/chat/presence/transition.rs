//! An interruptible crossfade scoped to one visible bot on one surface.

use std::time::{Duration, Instant};

use gpui::InteractiveElement as _;
use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use super::{BotPresence, Motion, dot_opacity, gaze, rest_pose, smoothstep};
use crate::assets::{CIRCLE_QUESTION_FILL, TRIANGLE_ALERT_FILL};
use crate::models::AgentSummary;
use crate::theme::{ActiveRushTheme as _, RADIUS_PILL, hex};
use crate::views::chat::avatar::{
    AvatarPose, ResolvedBotAvatar, animated_body, animated_eyes, hash_seed, resolve_shown_avatar,
};

const FADE: Duration = Duration::from_millis(150);
const LEAN_SETTLE: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    presence: BotPresence,
    motion: Motion,
    faces_operator: bool,
}

#[derive(Clone, Copy)]
struct Layer {
    look: Look,
    started: Instant,
    from_weight: f32,
}

impl Layer {
    fn weight(self, target: Look, progress: f32) -> f32 {
        self.from_weight * (1.0 - progress) + if self.look == target { progress } else { 0.0 }
    }

    fn gaze(self, now: Instant, seed: u32, reduced: bool) -> Option<gaze::Gaze> {
        (!reduced && self.look.motion != Motion::Dots).then(|| {
            gaze::sample(
                self.look.presence,
                self.look.motion,
                now - self.started,
                seed,
            )
        })
    }

    fn placement(self, now: Instant, rest: AvatarPose, seed: u32, reduced: bool) -> Placement {
        let phase = self.phase(now, reduced).0;
        let rest = if self.look.faces_operator {
            AvatarPose::default()
        } else {
            rest
        };
        let (mut pose, mut y) = self.look.motion.frame(phase, rest);
        if let Some(eyes) = self.gaze(now, seed, reduced) {
            let focus = if self.look.faces_operator { 4.0 } else { 1.0 };
            pose.eye_dx_tenths = (pose.eye_dx_tenths / 2.0 + eyes.x / focus).clamp(-33.0, 33.0);
            pose.eye_dy_tenths = eyes.y / focus;
            pose.lid_closure = eyes.closure;
            if let Some(lean) = eyes.lean {
                pose.tilt_tenths = pose.tilt_tenths * 0.25 + lean.tilt_tenths / focus;
                // Shift the centre with the tilt so the bot leans from its base.
                pose.body_dx_tenths = 160.0 * pose.rotation().0.sin();
                y += lean.drop_px / focus;
            }
        }
        (pose, y)
    }

    fn phase(self, now: Instant, reduced: bool) -> (f32, bool) {
        let Some((period, repeats)) = self.look.motion.cycle() else {
            return (0.0, false);
        };
        if reduced {
            return (if repeats { 0.0 } else { 1.0 }, false);
        }
        let elapsed = now.duration_since(self.started);
        if repeats {
            let fraction =
                (elapsed.as_nanos() % period.as_nanos()) as f32 / period.as_nanos() as f32;
            (fraction, true)
        } else {
            (
                (elapsed.as_secs_f32() / period.as_secs_f32()).min(1.0),
                elapsed < period,
            )
        }
    }
}

type Placement = (AvatarPose, f32);

struct Crossfade {
    target: Look,
    layers: Vec<Layer>,
    changed_at: Instant,
    from_pose: Placement,
    seed: u32,
    wake: Option<(Instant, gpui::Task<()>)>,
}

impl Crossfade {
    fn new(target: Look, now: Instant, rest: AvatarPose, seed: u32) -> Self {
        Self {
            target,
            layers: vec![Layer {
                look: target,
                started: now,
                from_weight: 1.0,
            }],
            changed_at: now,
            from_pose: (rest, 0.0),
            seed,
            wake: None,
        }
    }

    // The new expression is readable before the body finishes transferring
    // its weight. Dots, badges and the celebration keep their own fade timing.
    fn pose_duration(&self) -> Duration {
        if self
            .layers
            .iter()
            .all(|l| matches!(l.look.motion, Motion::Rest | Motion::Sway))
        {
            LEAN_SETTLE
        } else {
            FADE
        }
    }

    fn progress(&self, now: Instant, duration: Duration) -> f32 {
        if self.layers.len() == 1 {
            return 1.0;
        }
        let t =
            (now.duration_since(self.changed_at).as_secs_f32() / duration.as_secs_f32()).min(1.0);
        smoothstep(t)
    }

    fn placement(&self, now: Instant, rest: AvatarPose, reduced: bool) -> Placement {
        let target = self
            .layers
            .iter()
            .find(|l| l.look == self.target)
            .expect("target layer");
        let (pose, y) = target.placement(now, rest, self.seed, reduced);
        let t = self.progress(now, self.pose_duration());
        if t == 1.0 {
            return (pose, y);
        }
        let (from, start_y) = self.from_pose;
        if target.look.motion == Motion::Dots || t == 0.0 {
            return (from, start_y);
        }
        // Choose the arc once at the hand-off. A moving target (especially a resumed
        // spin) can pass 180° during the fade without making the head turn backwards.
        let initial_tilt = target
            .placement(self.changed_at, rest, self.seed, reduced)
            .0
            .tilt_tenths;
        let shortest_arc = |a: f32, b: f32| (b - a + 1800.0).rem_euclid(3600.0) - 1800.0;
        let arc = shortest_arc(from.tilt_tenths, initial_tilt)
            + shortest_arc(initial_tilt, pose.tilt_tenths);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        (
            AvatarPose {
                tilt_tenths: (from.tilt_tenths + arc * t).rem_euclid(3600.0),
                body_dx_tenths: lerp(from.body_dx_tenths, pose.body_dx_tenths),
                eye_dx_tenths: lerp(from.eye_dx_tenths, pose.eye_dx_tenths),
                eye_dy_tenths: lerp(from.eye_dy_tenths, pose.eye_dy_tenths),
                lid_closure: lerp(from.lid_closure, pose.lid_closure),
            },
            start_y + (y - start_y) * t,
        )
    }

    fn advance(&mut self, target: Look, now: Instant, rest: AvatarPose, reduced: bool) {
        if reduced {
            if self.target != target || self.layers.len() > 1 {
                *self = Self::new(target, now, rest, self.seed);
            }
            return;
        }
        let progress = self.progress(now, FADE);
        if self.target != target {
            self.from_pose = self.placement(now, rest, false);
            for layer in &mut self.layers {
                layer.from_weight = layer.weight(self.target, progress);
            }
            self.layers.retain(|l| l.from_weight > 0.0);
            if !self.layers.iter().any(|l| l.look == target) {
                self.layers.push(Layer {
                    look: target,
                    started: now,
                    from_weight: 0.0,
                });
            }
            self.target = target;
            self.changed_at = now;
        } else if self.layers.len() > 1 && now - self.changed_at >= self.pose_duration() {
            self.layers.retain(|l| l.look == target);
            self.layers[0].from_weight = 1.0;
        }
    }
}

#[derive(IntoElement)]
struct PresenceAvatar {
    bot_id: SharedString,
    resolved: ResolvedBotAvatar,
    size: f32,
    target: Look,
}

impl RenderOnce for PresenceAvatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        let rest = rest_pose(&self.bot_id);
        let seed = hash_seed(&self.bot_id);
        let handle = window.use_keyed_state(self.bot_id, cx, |_, _| {
            Crossfade::new(self.target, now, rest, seed)
        });
        handle.update(cx, |s, _| s.advance(self.target, now, rest, reduced));
        let state = handle.read(cx);
        let theme = cx.rush_theme();
        let progress = state.progress(now, FADE);
        let (pose, y) = state.placement(now, rest, reduced);
        // Layout origins snap to device pixels. Both masks stay in the same fixed
        // box, with fractional motion applied after snapping during paint.
        let offset = gpui::point(px(pose.body_dx_tenths * self.size / 640.0), px(y));
        let mut body = div().relative().size_full();
        let mut animating = state.layers.len() > 1;

        let dots_weight: f32 = state
            .layers
            .iter()
            .filter(|l| l.look.motion == Motion::Dots)
            .map(|l| l.weight(state.target, progress))
            .sum();
        if dots_weight < 1.0 {
            body = body.child(
                animated_body(self.resolved, self.size, theme.is_dark, pose, offset)
                    .absolute()
                    .top_0()
                    .left_0()
                    .opacity(1.0 - dots_weight),
            );
        }
        let mut eye_weights = [0.0; super::BotAvatarExpression::ALL.len()];
        let mut hold = None;
        for layer in &state.layers {
            let weight = layer.weight(state.target, progress);
            if weight == 0.0 {
                continue;
            }
            let (phase, active) = layer.phase(now, reduced);
            animating |= active;
            if layer.look.motion == Motion::Dots {
                let accent = hex(self.resolved.color.paint(theme.is_dark).fill);
                body = body.child(
                    gpui_component::h_flex()
                        .absolute()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px((self.size * 0.08).max(1.5)))
                        .children((0..3).map(|i| {
                            let side = self.size * if i == 1 { 0.3 } else { 0.2 };
                            div()
                                .size(px(side))
                                .rounded(RADIUS_PILL)
                                .bg(accent.opacity(weight * dot_opacity(phase, i)))
                        })),
                );
            } else {
                let expression = layer
                    .look
                    .motion
                    .expression(layer.look.presence)
                    .unwrap_or(self.resolved.expression);
                eye_weights[expression as usize] += weight;
                if layer.look == state.target
                    && let Some(eyes) = layer.gaze(now, state.seed, reduced)
                {
                    animating |= eyes.hold.is_zero();
                    hold = Some(eyes.hold);
                }
            }
        }
        for expression in super::BotAvatarExpression::ALL {
            let weight = eye_weights[expression as usize];
            if weight > 0.0 {
                let face = ResolvedBotAvatar {
                    expression,
                    ..self.resolved
                };
                body = body.child(
                    animated_eyes(face, self.size, theme.is_dark, pose, offset)
                        .absolute()
                        .top_0()
                        .left_0()
                        .opacity(weight),
                );
            }
        }
        let side = (self.size * 0.34).clamp(14.0, 22.0);
        for layer in &state.layers {
            let (icon, color) = match layer.look.presence {
                BotPresence::Waiting => (CIRCLE_QUESTION_FILL, theme.attention),
                BotPresence::Blocked => (TRIANGLE_ALERT_FILL, theme.danger),
                _ => continue,
            };
            let alpha = layer.weight(state.target, progress);
            if alpha > 0.0 {
                body = body.child(
                    gpui::svg()
                        .path(icon)
                        .absolute()
                        .right(px(0.0))
                        .top(px(0.0))
                        .size(px(side))
                        .text_color(color.opacity(alpha)),
                );
            }
        }
        if animating {
            window.request_animation_frame();
            hold = None;
        }
        // A still pose can sleep until the next eye movement. Drop the timer on unmount.
        handle.update(cx, |state, cx| match hold {
            None => state.wake = None,
            Some(delay) => {
                let at = now + delay;
                if state.wake.as_ref().is_some_and(|(until, _)| {
                    *until > now && *until <= at + Duration::from_millis(1)
                }) {
                    return;
                }
                let timer = cx.background_executor().timer(delay);
                let task = cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
                state.wake = Some((at, task));
            }
        });
        body
    }
}

pub fn render_presence_avatar(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size: f32,
    presence: BotPresence,
    active_tool: Option<&str>,
    hovered: bool,
) -> AnyElement {
    let motion = Motion::of(presence, active_tool);
    let bot_id = agent.map_or(id_hint, |a| a.id.as_str());
    div()
        .id(element_id.into())
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(PresenceAvatar {
            bot_id: SharedString::from(bot_id.to_owned()),
            resolved: resolve_shown_avatar(agent, id_hint),
            size,
            target: Look {
                presence,
                motion,
                faces_operator: motion == Motion::Rest && hovered,
            },
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(presence: BotPresence, tool: Option<&str>) -> Look {
        Look {
            presence,
            motion: Motion::of(presence, tool),
            faces_operator: false,
        }
    }

    fn weights(s: &Crossfade, now: Instant) -> Vec<f32> {
        s.layers
            .iter()
            .map(|l| l.weight(s.target, s.progress(now, FADE)))
            .collect()
    }

    #[test]
    fn resting_and_working_shift_weight_and_respect_reduced_motion() {
        let start = Instant::now();
        let rest = rest_pose("linh-writer");
        for presence in [BotPresence::Idle, BotPresence::Working] {
            let layer = Layer {
                look: look(presence, None),
                started: start,
                from_weight: 1.0,
            };
            let fixed = layer.placement(start, rest, 0, true);
            let mut left = 0.0_f32;
            let mut right = 0.0_f32;
            let mut lowest = f32::MIN;
            let mut highest = f32::MAX;
            let mut previous = layer.placement(start, rest, 0, false);
            for frame in 1..=300 {
                let now = start + Duration::from_millis(frame * 16);
                let (pose, y) = layer.placement(now, rest, 0, false);
                left = left.min(pose.body_dx_tenths);
                right = right.max(pose.body_dx_tenths);
                lowest = lowest.max(y);
                highest = highest.min(y);
                assert!((pose.tilt_tenths - previous.0.tilt_tenths).abs() <= 10.0);
                assert!((y - previous.1).abs() < 0.5);
                assert_eq!(layer.placement(now, rest, 0, true), fixed);
                previous = (pose, y);
            }
            assert!(left < -5.0 && right > 5.0, "{presence:?}: {left}..{right}");
            let min_drop = if presence == BotPresence::Working {
                2.0
            } else {
                0.4
            };
            assert!(lowest - highest > min_drop);
        }
    }

    #[test]
    fn a_lean_can_reverse_after_the_new_expression_has_finished_fading_in() {
        let start = Instant::now();
        let rest = rest_pose("linh-writer");
        let idle = look(BotPresence::Idle, None);
        let work = look(BotPresence::Working, None);
        let mut fade = Crossfade::new(idle, start, rest, 0);
        fade.advance(work, start, rest, false);
        let mid = start + FADE;
        fade.advance(work, mid, rest, false);
        assert_eq!(weights(&fade, mid), [0.0, 1.0]);
        assert!(fade.progress(mid, fade.pose_duration()) < 1.0);
        let pose = fade.placement(mid, rest, false);
        fade.advance(idle, mid, rest, false);
        assert_eq!(fade.placement(mid, rest, false), pose);
        fade.advance(idle, mid + LEAN_SETTLE, rest, false);
        assert_eq!(fade.layers.len(), 1);
    }

    #[test]
    fn reversing_a_badge_swap_keeps_the_visible_mix_and_ongoing_phase() {
        let start = Instant::now();
        let rest = rest_pose("builder");
        let waiting = look(BotPresence::Waiting, None);
        let blocked = look(BotPresence::Blocked, None);
        let mut fade = Crossfade::new(waiting, start, rest, 0);
        let swap = start + Duration::from_millis(400);
        fade.advance(blocked, swap, rest, false);
        assert_eq!(weights(&fade, swap), [1.0, 0.0]);
        let reverse = swap + FADE / 2;
        let before = weights(&fade, reverse);
        assert!(before.iter().all(|&v| v > 0.0 && v < 1.0));
        let pose = fade.placement(reverse, rest, false);
        fade.advance(waiting, reverse, rest, false);
        assert_eq!(weights(&fade, reverse), before);
        assert_eq!(fade.placement(reverse, rest, false), pose);
        assert_eq!(fade.layers[0].started, start);
        fade.advance(waiting, reverse + FADE, rest, false);
        assert_eq!(weights(&fade, reverse + FADE), [1.0]);
        assert_eq!(fade.layers[0].look.presence, BotPresence::Waiting);
    }

    #[test]
    fn returning_to_an_interrupted_spin_keeps_its_direction_across_half_a_turn() {
        let start = Instant::now();
        let rest = rest_pose("main");
        let done = look(BotPresence::Done, None);
        let working = look(BotPresence::Working, None);
        let mut fade = Crossfade::new(done, start, rest, 0);
        fade.advance(working, start + Duration::from_millis(256), rest, false);
        let resume = start + Duration::from_millis(346);
        fade.advance(done, resume, rest, false);
        let mut previous = fade.placement(resume, rest, false).0.tilt_tenths;
        for frame in 1..=9 {
            let now = resume + Duration::from_millis(frame * 16);
            let angle = fade.placement(now, rest, false).0.tilt_tenths;
            let step = (angle - previous + 1800.0).rem_euclid(3600.0) - 1800.0;
            assert!(
                (0.0..500.0).contains(&step),
                "spin moved {step} tenths on frame {frame}"
            );
            previous = angle;
        }
    }

    #[test]
    fn a_third_state_can_interrupt_dots_and_reduce_motion_finishes_immediately() {
        let start = Instant::now();
        let rest = rest_pose("main");
        let idle = look(BotPresence::Idle, None);
        let dots = look(BotPresence::Thinking, None);
        let search = look(BotPresence::Working, Some("web_search"));
        let mut fade = Crossfade::new(idle, start, rest, 0);
        fade.advance(dots, start, rest, false);
        let mid = start + Duration::from_millis(50);
        let mut expected = weights(&fade, mid);
        expected.push(0.0);
        fade.advance(search, mid, rest, false);
        assert_eq!(weights(&fade, mid), expected);
        let finish = mid + Duration::from_millis(30);
        fade.advance(search, finish, rest, true);
        assert_eq!(weights(&fade, finish), [1.0]);
        assert_eq!(fade.layers[0].look.motion, Motion::Glance);
        assert_eq!(fade.layers[0].phase(finish, true), (0.0, false));
        assert!(fade.layers[0].gaze(finish, fade.seed, true).is_none());
        let still = fade.placement(finish, rest, true);
        assert_eq!(still.0.lid_closure, 0.0);
        assert_eq!(
            fade.placement(finish + Duration::from_secs(2), rest, true),
            still
        );
    }
}
