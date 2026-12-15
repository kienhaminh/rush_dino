//! An interruptible crossfade scoped to one visible bot on one surface.

use std::time::{Duration, Instant};

use gpui::InteractiveElement as _;
use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use super::{BotPresence, Motion, acting, choreography, gaze, pacing, rest_pose, smoothstep};
use crate::assets::{CIRCLE_QUESTION_FILL, TRIANGLE_ALERT_FILL};
use crate::models::AgentSummary;
use crate::theme::ActiveRushTheme as _;
use crate::views::chat::avatar::{
    AvatarPose, ResolvedBotAvatar, animated_avatar, hash_seed, resolve_shown_avatar,
};

const FADE: Duration = Duration::from_millis(150);
const EYE_SETTLE: Duration = Duration::from_millis(110);
const LEAN_SETTLE: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    presence: BotPresence,
    motion: Motion,
    faces_operator: bool,
    species: crate::views::chat::avatar::BotAvatarShape,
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

    fn eye_seed(self, seed: u32) -> u32 {
        seed ^ (self.look.species as u32).wrapping_mul(0x9e37_79b9)
    }

    fn gaze(self, now: Instant, seed: u32, reduced: bool) -> Option<gaze::Gaze> {
        (!reduced).then(|| {
            gaze::sample(
                self.look.presence,
                self.look.motion,
                now - self.started,
                self.eye_seed(seed),
            )
        })
    }

    fn work_prop(
        self,
        props: &mut rushdino_dino::Props,
        weight: f32,
        now: Instant,
        seed: u32,
        reduced: bool,
    ) {
        let motion = self.look.motion;
        let phase = || {
            if reduced {
                0.39
            } else {
                gaze::work_phase(motion, now - self.started, self.eye_seed(seed))
            }
        };
        match motion {
            Motion::Glance => props.book(weight, phase()),
            Motion::Writing => props.pencil(weight, phase()),
            _ => {}
        }
    }

    fn action(self, now: Instant, seed: u32, reduced: bool) -> Option<choreography::Action> {
        choreography::sample(
            self.look.species,
            self.look.motion,
            now - self.started,
            seed,
            reduced,
        )
    }

    fn placement(self, now: Instant, rest: AvatarPose, seed: u32, reduced: bool) -> Placement {
        if let Some(mut action) = self.action(now, seed, reduced) {
            let pose = &mut action.pose;
            if let Some(eyes) = self.gaze(now, seed, reduced) {
                pose.eye_dx_tenths = (pose.eye_dx_tenths + 0.22 * eyes.x).clamp(-33., 33.);
                pose.eye_dy_tenths += 0.16 * eyes.y;
                pose.yaw += 0.13 * eyes.yaw;
                pose.pitch += 0.12 * eyes.pitch;
                pose.lid_closure =
                    eyes.closure * (1. - smoothstep(((pose.wink - 0.34) / 0.66).clamp(0., 1.)));
                pose.breath = eyes.breath;
            }
            return (action.pose, action.y);
        }
        let phase = self.phase(now, reduced).0;
        // Slide the facial features towards the middle on hover.
        // Keep a small head tilt so the pose stays relaxed.
        let rest = if self.look.faces_operator {
            AvatarPose {
                yaw: -16.0,
                pitch: -1.8,
                eye_dx_tenths: -9.,
                eye_dy_tenths: -2.,
                tilt_tenths: 18.,
                ..AvatarPose::default()
            }
        } else {
            rest
        };
        let (mut pose, mut y) = self.look.motion.frame(phase, rest);
        if let Some(eyes) = self.gaze(now, seed, reduced) {
            let focus = if self.look.faces_operator { 7.0 } else { 1.0 };
            if !self.look.faces_operator {
                pose.eye_dx_tenths *= 0.5;
                pose.yaw *= 0.45;
            }
            pose.eye_dx_tenths = (pose.eye_dx_tenths + eyes.x / focus).clamp(-33.0, 33.0);
            pose.eye_dy_tenths += eyes.y / focus;
            pose.lid_closure = eyes.closure;
            pose.yaw += eyes.yaw / focus;
            pose.pitch += eyes.pitch / focus;
            pose.breath = eyes.breath;
            if let Some(lean) = eyes.lean {
                pose.tilt_tenths = pose.tilt_tenths * 0.25 + lean.tilt_tenths / focus;
                // Shift the centre with the tilt so the bot leans from its base.
                pose.body_dx_tenths = 160.0 * pose.rotation().0.sin();
                y += lean.drop_px / focus;
            }
        }
        if reduced && matches!(self.look.motion, Motion::Glance | Motion::Writing) {
            pose.eye_dy_tenths = 29.;
            pose.pitch = 2.;
        }
        if !reduced {
            acting::apply(
                self.look.species,
                self.look.motion,
                now - self.started,
                seed,
                &mut pose,
                &mut y,
            );
        }
        (pose, y)
    }

    fn phase(self, now: Instant, reduced: bool) -> (f32, bool) {
        let Some(period) = self.look.motion.cycle() else {
            return (0.0, false);
        };
        if reduced {
            return (0.0, false);
        }
        let elapsed = now.duration_since(self.started);
        let fraction = (elapsed.as_nanos() % period.as_nanos()) as f32 / period.as_nanos() as f32;
        (fraction, true)
    }
}

type Placement = (AvatarPose, f32);

enum Departure {
    Moving(Layer),
    Interrupted(Placement),
}

struct Crossfade {
    target: Look,
    layers: Vec<Layer>,
    changed_at: Instant,
    sampled_at: Instant,
    departure: Departure,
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
            sampled_at: now,
            departure: Departure::Interrupted((rest, 0.0)),
            seed,
            wake: None,
        }
    }

    // The new expression is readable before the body finishes transferring
    // its weight. Bubbles, badges and the celebration keep their own fade timing.
    fn pose_duration(&self) -> Duration {
        if self.layers.iter().any(|l| {
            matches!(
                l.look.motion,
                Motion::Rest
                    | Motion::Glance
                    | Motion::Writing
                    | Motion::Sway
                    | Motion::Celebrate
                    | Motion::Ponder
            )
        }) {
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
        // Carry the outgoing momentum through a normal hand-off. For a
        // reversal use the exact mixed pose visible at the interruption.
        let (from, start_y) = match self.departure {
            Departure::Moving(layer) => layer.placement(now, rest, self.seed, reduced),
            Departure::Interrupted(pose) => pose,
        };
        if t == 0.0 {
            return (from, start_y);
        }
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let gaze_t = self.progress(now, EYE_SETTLE);
        let eyes = |a: f32, b: f32| a + (b - a) * gaze_t;
        (
            AvatarPose {
                tilt_tenths: lerp(from.tilt_tenths, pose.tilt_tenths),
                body_dx_tenths: lerp(from.body_dx_tenths, pose.body_dx_tenths),
                pitch: lerp(from.pitch, pose.pitch),
                yaw: lerp(from.yaw, pose.yaw),
                breath: lerp(from.breath, pose.breath),
                eye_dx_tenths: eyes(from.eye_dx_tenths, pose.eye_dx_tenths),
                eye_dy_tenths: eyes(from.eye_dy_tenths, pose.eye_dy_tenths),
                lid_closure: lerp(from.lid_closure, pose.lid_closure),
                wink: lerp(from.wink, pose.wink),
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
            self.departure = if self.layers.len() == 1 {
                Departure::Moving(self.layers[0])
            } else {
                Departure::Interrupted(self.placement(now, rest, false))
            };
            // Hover changes attention without restarting a breath or blink.
            let started = self
                .layers
                .iter()
                .find(|l| l.look.motion == target.motion && l.look.presence == target.presence)
                .map_or(now, |l| l.started);
            for layer in &mut self.layers {
                layer.from_weight = layer.weight(self.target, progress);
            }
            self.layers.retain(|l| l.from_weight > 0.0);
            if !self.layers.iter().any(|l| l.look == target) {
                self.layers.push(Layer {
                    look: target,
                    started,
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
        let refresh = reduced
            || self.target.faces_operator
            || self.size > 64.
            || pacing::due(window, cx, handle.entity_id());
        handle.update(cx, |s, _| {
            if refresh
                || s.target != self.target
                || s.wake.is_some()
                || now.saturating_duration_since(s.sampled_at) >= Duration::from_millis(140)
            {
                s.advance(self.target, now, rest, reduced);
                s.sampled_at = now;
            }
        });
        let state = handle.read(cx);
        let now = state.sampled_at;
        let theme = cx.rush_theme();
        let progress = state.progress(now, FADE);
        let placement = state.placement(now, rest, reduced);
        let scale = window.scale_factor();
        let mut body = div().relative().size_full();
        let mut animating = state.layers.len() > 1;

        let mut props = rushdino_dino::Props::default();
        let mut face_weights = [0.0; super::BotAvatarExpression::ALL.len()];
        let mut hold = None;
        for layer in &state.layers {
            let weight = layer.weight(state.target, progress);
            if weight == 0.0 {
                continue;
            }
            if let Some(action) = layer.action(now, state.seed, reduced) {
                animating |= action.active;
                if layer.look.motion == Motion::Ponder {
                    props.thought(weight, action.phase);
                }
                action.add_face(&mut face_weights, weight);
            } else {
                layer.work_prop(&mut props, weight, now, state.seed, reduced);
                animating |= layer.phase(now, reduced).1;
                let expression = layer
                    .look
                    .motion
                    .expression(layer.look.presence)
                    .unwrap_or(self.resolved.expression);
                face_weights[expression as usize] += weight;
            }
            if layer.look == state.target
                && let Some(eyes) = layer.gaze(now, state.seed, reduced)
            {
                animating |= eyes.hold.is_zero();
                hold = Some(eyes.hold);
            }
        }
        // One opaque portrait stays in view while the bubble grows or recedes.
        body = body.child(animated_avatar(
            self.resolved,
            self.size,
            theme.is_dark,
            placement,
            rushdino_dino::ExpressionMix::new(face_weights),
            props,
            scale,
        ));
        for layer in &state.layers {
            let alpha = layer.weight(state.target, progress);
            if alpha > 0.0 {
                body = body.children(attention_badge(layer.look.presence, self.size, alpha, cx));
            }
        }
        if animating {
            pacing::request(window, cx, handle.entity_id(), self.size);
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

fn attention_badge(presence: BotPresence, size: f32, alpha: f32, cx: &App) -> Option<AnyElement> {
    let theme = cx.rush_theme();
    let badge = (size * 0.29).clamp(14.0, 22.0);
    let inset = px((size * 0.09 - badge * 0.5 - 3.).clamp(-5.5, 0.0));
    // Keep the triangle clear of the horn on compact portraits.
    let (icon, color, side) = match presence {
        BotPresence::Waiting => (CIRCLE_QUESTION_FILL, theme.attention, badge),
        BotPresence::Blocked => (
            TRIANGLE_ALERT_FILL,
            theme.danger,
            if size <= 84.0 {
                (badge - 2.0).max(14.0)
            } else {
                badge
            },
        ),
        _ => return None,
    };
    Some(
        gpui::svg()
            .path(icon)
            .absolute()
            .right(inset)
            .top(inset)
            .size(px(side))
            .text_color(color.opacity(alpha))
            .into_any_element(),
    )
}

pub(in crate::views::chat) fn static_presence_avatar(
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size: f32,
    presence: BotPresence,
    cx: &App,
) -> AnyElement {
    let avatar = crate::views::chat::avatar::render_bot_avatar(agent, id_hint, size, cx);
    let Some(badge) = attention_badge(presence, size, 1.0, cx) else {
        return avatar;
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(avatar)
        .child(badge)
        .into_any_element()
}

pub fn render_presence_avatar(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size: f32,
    presence: BotPresence,
    work: super::Work<'_>,
    hovered: bool,
) -> AnyElement {
    let motion = Motion::for_agent(presence, work, agent);
    let bot_id = agent.map_or(id_hint, |a| a.id.as_str());
    let resolved = resolve_shown_avatar(agent, id_hint);
    div()
        .id(element_id.into())
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(PresenceAvatar {
            bot_id: SharedString::from(bot_id.to_owned()),
            resolved,
            size,
            target: Look {
                presence,
                motion,
                faces_operator: motion == Motion::Rest && hovered,
                species: resolved.shape,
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
            species: crate::views::chat::avatar::BotAvatarShape::Rex,
        }
    }

    fn weights(s: &Crossfade, now: Instant) -> Vec<f32> {
        s.layers
            .iter()
            .map(|l| l.weight(s.target, s.progress(now, FADE)))
            .collect()
    }

    #[test]
    fn reduced_motion_freezes_distinct_work_props_and_normal_motion_advances_them() {
        let started = Instant::now();
        let prop = |tool, ms, reduced| {
            let layer = Layer {
                look: look(BotPresence::Working, Some(tool)),
                started,
                from_weight: 1.,
            };
            let mut result = rushdino_dino::Props::default();
            layer.work_prop(
                &mut result,
                1.,
                started + Duration::from_millis(ms),
                42,
                reduced,
            );
            result
        };
        for tool in ["read", "write"] {
            assert_ne!(prop(tool, 0, true), Default::default());
            assert_eq!(prop(tool, 0, true), prop(tool, 900, true));
            assert_ne!(prop(tool, 0, false), prop(tool, 900, false));
        }
        assert_ne!(prop("read", 0, true), prop("write", 0, true));
        assert_eq!(prop("bash", 0, false), Default::default());
    }

    #[test]
    fn resolved_species_change_full_placement_smoothly() {
        use crate::views::chat::avatar::BotAvatarShape;
        let start = Instant::now();
        let rest = rest_pose("same-bot");
        for presence in [
            BotPresence::Idle,
            BotPresence::Thinking,
            BotPresence::Working,
            BotPresence::Done,
        ] {
            let poses: Vec<_> = BotAvatarShape::ALL
                .into_iter()
                .map(|species| {
                    let layer = Layer {
                        look: Look {
                            species,
                            ..look(presence, None)
                        },
                        started: start,
                        from_weight: 1.0,
                    };
                    let mut previous = layer.placement(start, rest, 71, false);
                    for frame in 1..=100 {
                        let current = layer.placement(
                            start + Duration::from_millis(frame * 16),
                            rest,
                            71,
                            false,
                        );
                        assert!(
                            (current.0.tilt_tenths - previous.0.tilt_tenths).abs() < 12.0,
                            "{species:?} {presence:?}"
                        );
                        assert!(
                            (current.1 - previous.1).abs() < 0.7,
                            "{species:?} {presence:?}"
                        );
                        previous = current;
                    }
                    layer.placement(start + Duration::from_millis(700), rest, 71, false)
                })
                .collect();
            for i in 0..poses.len() {
                for j in 0..i {
                    assert_ne!(poses[i], poses[j], "{presence:?}");
                }
            }
        }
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
    fn an_interrupted_landing_preserves_the_rendered_pose_on_both_handoffs() {
        let start = Instant::now();
        let rest = rest_pose("main");
        let done = look(BotPresence::Done, None);
        let working = look(BotPresence::Working, None);
        let mut fade = Crossfade::new(done, start, rest, 0);
        for (ms, next) in [(435, working), (522, done)] {
            let now = start + Duration::from_millis(ms);
            let before = fade.placement(now, rest, false);
            fade.advance(next, now, rest, false);
            assert_eq!(fade.placement(now, rest, false), before);
            let after = fade.placement(now + Duration::from_millis(16), rest, false);
            assert!((after.1 - before.1).abs() < 0.6);
            assert!((after.0.tilt_tenths - before.0.tilt_tenths).abs() < 12.);
        }
    }

    #[test]
    fn hover_looks_toward_the_viewer_eyes_first_from_either_side() {
        let start = Instant::now();
        let idle = look(BotPresence::Idle, None);
        let hover = Look {
            faces_operator: true,
            ..idle
        };
        for seed in [0, 1600, 3890, 4210, 5600, 9500] {
            let rest = rest_pose("main");
            let mut fade = Crossfade::new(idle, start, rest, seed);
            let initial = fade.placement(start, rest, false).0;
            fade.advance(hover, start, rest, false);
            let early = start + EYE_SETTLE;
            let mid = fade.placement(early, rest, false).0;
            let goal = fade.layers[1].placement(early, rest, seed, false).0;
            assert!((mid.eye_dx_tenths - goal.eye_dx_tenths).abs() < 0.001);
            let settled = fade.placement(start + LEAN_SETTLE, rest, false).0;
            assert!(initial.yaw > mid.yaw && mid.yaw > settled.yaw);
            assert!((settled.yaw + 16.).abs() < 2.);
        }
    }

    #[test]
    fn hovering_does_not_restart_blinks_or_breaths() {
        let start = Instant::now();
        let rest = rest_pose("main");
        let idle = look(BotPresence::Idle, None);
        let mut fade = Crossfade::new(idle, start, rest, 0);
        let hover = Look {
            faces_operator: true,
            ..idle
        };
        fade.advance(hover, start + Duration::from_millis(3570), rest, false);
        let blink = start + Duration::from_millis(3720);
        let pose = fade.placement(blink, rest, false).0;
        assert_eq!(pose.lid_closure, 100.);
        assert_eq!(
            pose.breath,
            fade.layers[0].placement(blink, rest, 0, false).0.breath
        );
    }

    #[test]
    fn a_third_state_can_interrupt_a_thought_and_reduce_motion_finishes_immediately() {
        let start = Instant::now();
        let rest = rest_pose("main");
        let idle = look(BotPresence::Idle, None);
        let thought = look(BotPresence::Thinking, None);
        let search = look(BotPresence::Working, Some("web_search"));
        let mut fade = Crossfade::new(idle, start, rest, 0);
        fade.advance(thought, start, rest, false);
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
