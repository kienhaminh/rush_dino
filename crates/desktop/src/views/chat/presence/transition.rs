//! Only the visible inspector owns an animation clock. Roster rows are static.
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use rushdino_dino::portrait::{Frame, Motion, State};
use std::time::{Duration, Instant};

use super::BotPresence;
use crate::assets::{CIRCLE_QUESTION_FILL, TRIANGLE_ALERT_FILL};
use crate::models::AgentSummary;
use crate::theme::ActiveRushTheme as _;
use crate::views::chat::avatar::{LiveAvatar, ResolvedBotAvatar, resolve_shown_avatar};

#[derive(Default)]
struct Playback {
    motion: Motion,
    live: Option<LiveAvatar>,
    sampled: Option<Instant>,
    hovered: bool,
    hover_seconds: f32,
    looking: Option<LookAround>,
    wake: Option<Subscription>,
}

// One performance per deliberate hover. Leaving after the first beat
// lets the turn finish. Real work always takes priority over the gesture.
#[derive(Default)]
struct LookAround {
    seconds: f32,
    mix: f32,
    interrupted: bool,
}

impl Playback {
    fn sample(&mut self, target: State, now: Instant, reduced: bool) -> Frame {
        let target = if target == State::Rest && self.hovered {
            State::Hello
        } else {
            target
        };
        if reduced {
            self.sampled = None;
            self.looking = None;
            self.hover_seconds = 0.;
            self.motion.advance(target, 0., true);
            return Frame::still(target);
        }
        // Avoid skipping an entire gesture on resume or after a stalled frame.
        let dt = self
            .sampled
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        let dt = dt.as_secs_f32().min(0.08);
        let frame = self.motion.advance(target, dt, false);
        const GREETING: f32 = 1.35;
        const END: f32 = rushdino_dino::portrait::turn::SECONDS as f32;
        if target == State::Hello {
            let before = self.hover_seconds;
            self.hover_seconds += dt;
            if before < GREETING && self.hover_seconds >= GREETING && self.looking.is_none() {
                self.looking = Some(LookAround::default());
            }
        } else {
            self.hover_seconds = 0.;
        }
        let Some(look) = &mut self.looking else {
            return frame;
        };
        look.seconds += dt;
        look.interrupted |= !matches!(target, State::Rest | State::Hello);
        look.mix = if look.interrupted {
            (look.mix - dt / 0.16).max(0.)
        } else {
            (look.seconds.min(END - look.seconds) / 0.28).clamp(0., 1.)
        };
        if look.mix == 0. {
            self.looking = None;
            return frame;
        }
        let t = look.mix;
        frame.with_turn(look.seconds, t * t * (3. - 2. * t))
    }
}

#[derive(IntoElement)]
struct PresenceAvatar {
    bot_id: SharedString,
    resolved: ResolvedBotAvatar,
    size: f32,
    target: State,
}

impl RenderOnce for PresenceAvatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        // Offscreen Metal fixtures advance the clock explicitly.
        let visible = window.is_visible() || cfg!(feature = "visual-snapshot");
        let handle = window.use_keyed_state(self.bot_id, cx, |window, cx| {
            cx.on_release_in(window, |state: &mut Playback, window, cx| {
                if let Some(live) = state.live.take() {
                    live.release(window, cx);
                }
            })
            .detach();
            Playback::default()
        });
        let (image, frame) = handle.update(cx, |state, cx| {
            if !reduced && !visible {
                let view = window.current_view();
                state.wake.get_or_insert_with(|| {
                    window.observe_window_visibility(move |visibility, _, cx| {
                        if visibility.is_visible() {
                            cx.notify(view);
                        }
                    })
                });
                state.sampled = None;
            } else {
                state.wake = None;
                if !reduced {
                    window.request_animation_frame();
                }
            }
            let frame = state.sample(self.target, now, reduced || !visible);
            LiveAvatar::show(&mut state.live, self.resolved, self.size, frame, window, cx)
        });
        let mut body = div()
            .id("portrait")
            .relative()
            .size_full()
            .on_hover(move |hovered, _, cx| {
                handle.update(cx, |state, cx| {
                    state.hovered = *hovered;
                    cx.notify();
                })
            })
            .child(image);
        if let Some((presence, alpha)) = displayed_badge(&frame) {
            body = body.children(attention_badge(presence, self.size, alpha, cx));
        }
        body
    }
}

// A question and an alert occupy the same corner. Fade through zero
// when the state changes directly between them, even on interruption.
fn displayed_badge(frame: &Frame) -> Option<(BotPresence, f32)> {
    let delta = frame.weight(State::Waiting) - frame.weight(State::Blocked);
    if delta > 0. {
        Some((BotPresence::Waiting, delta))
    } else if delta < 0. {
        Some((BotPresence::Blocked, -delta))
    } else {
        None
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
) -> AnyElement {
    let target = presence.portrait_state(work, agent);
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
            target,
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_is_idle_only_and_attention_tracks_interrupted_blends() {
        let mut player = Playback {
            hovered: true,
            ..Playback::default()
        };
        let now = Instant::now();
        assert_eq!(
            player.sample(State::Rest, now, false).weight(State::Hello),
            1.
        );
        let mut frame = Frame::default();
        for i in 1..=8 {
            frame = player.sample(State::Waiting, now + Duration::from_millis(i * 20), false);
        }
        let alpha = frame.weight(State::Waiting);
        assert!((0.4..0.6).contains(&alpha));
        let next = player.sample(State::Blocked, now + Duration::from_millis(160), false);
        assert_eq!(next.weight(State::Waiting), alpha);
        assert_eq!(next.weight(State::Blocked), 0.);
    }

    #[test]
    fn a_question_fades_out_before_the_warning_appears() {
        let mut clock = Motion::default();
        let mut badge = |state, dt| displayed_badge(&clock.advance(state, dt, false));
        assert_eq!(badge(State::Waiting, 0.), Some((BotPresence::Waiting, 1.)));
        assert_eq!(badge(State::Blocked, 0.16), None);
        assert_eq!(
            badge(State::Blocked, 0.16),
            Some((BotPresence::Blocked, 1.))
        );
        assert_eq!(badge(State::Waiting, 0.16), None);
    }

    #[test]
    fn sustained_hover_plays_once_and_work_interrupts_it() {
        let mut player = Playback {
            hovered: true,
            ..Default::default()
        };
        let now = Instant::now();
        let tick = |i, state, player: &mut Playback| {
            player.sample(state, now + Duration::from_millis(i * 20_u64), false)
        };
        for i in 0..=60 {
            tick(i, State::Rest, &mut player);
        }
        assert!(player.looking.is_none());
        for i in 61..=120 {
            tick(i, State::Rest, &mut player);
        }
        assert!(player.looking.is_some());
        player.hovered = false;
        tick(121, State::Rest, &mut player);
        assert!(player.looking.is_some());
        for i in 122..=132 {
            tick(i, State::Reading, &mut player);
        }
        assert!(player.looking.is_none());
        player.hovered = true;
        for i in 133..=225 {
            tick(i, State::Rest, &mut player);
        }
        assert!(player.looking.is_some());
        for i in 226..=790 {
            tick(i, State::Rest, &mut player);
        }
        assert!(player.looking.is_none());
        player.sample(State::Rest, now + Duration::from_secs(16), true);
        assert!(player.looking.is_none());
        assert_eq!(player.hover_seconds, 0.);
    }

    #[test]
    fn reduced_motion_is_stable_across_repaints() {
        let mut player = Playback::default();
        let now = Instant::now();
        player.sample(State::Writing, now, false);
        let frame = player.sample(State::Done, now, true);
        assert_eq!(frame, Frame::still(State::Done));
        assert_eq!(
            frame,
            player.sample(State::Done, now + Duration::from_secs(1), true)
        );
        assert!(player.sampled.is_none());
    }
}
