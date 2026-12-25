//! The faces of bots at work move in the sidebar's list. Every other face keeps still and moves
//! only under the pointer.
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, Subscription, Task, Window, div, px,
};
use rushdino_dino::portrait::{Frame, Motion, State};
use std::time::{Duration, Instant};

use super::BotPresence;
use crate::assets::{CIRCLE_QUESTION_FILL, TRIANGLE_ALERT_FILL};
use crate::models::AgentSummary;
use crate::theme::{ActiveRushTheme as _, next_face_frame};
use crate::views::chat::avatar::{LiveAvatar, ResolvedBotAvatar, resolve_shown_avatar};

/// When a face moves. Each of its frames has the window around it drawn again, so one that would
/// move all the time costs the app its rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Moves {
    /// By itself, at the calm pace of [`next_face_frame`].
    Always,
    /// While the pointer is over it, as smoothly as the display allows.
    #[default]
    OnHover,
}

#[derive(Default)]
struct Playback {
    moves: Moves,
    motion: Motion,
    live: Option<LiveAvatar>,
    sampled: Option<Instant>,
    hovered: bool,
    /// Runs until the next frame of a face that always moves.
    beat: Option<Task<()>>,
    wake: Option<Subscription>,
}

impl Playback {
    fn sample(&mut self, target: State, now: Instant, reduced: bool) -> Frame {
        let target = if target == State::Rest && self.hovered {
            State::Hello
        } else {
            target
        };
        // A face the pointer has left eases back to rest.
        let easing = target == State::Rest && self.sampled.is_some();
        if reduced || !(self.moves == Moves::Always || self.hovered || easing) {
            self.sampled = None;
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
        if self.motion.settled() {
            self.sampled = None;
            return Frame::still(target);
        }
        frame
    }
}

/// Holds a [`PresenceAvatarView`] entity inside `window.use_keyed_state` without letting the
/// keyed state's built-in observer forward animation frames to the parent view.
struct AvatarViewSlot(Entity<PresenceAvatarView>);

struct PresenceAvatarView {
    state_key: SharedString,
    resolved: ResolvedBotAvatar,
    size: f32,
    target: State,
    playback: Playback,
    _theme_sub: Subscription,
}

impl Render for PresenceAvatarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        // Offscreen Metal fixtures advance the clock explicitly.
        let visible = window.is_visible() || cfg!(feature = "visual-snapshot");
        if !reduced && !visible {
            let view = cx.entity_id();
            self.playback.wake.get_or_insert_with(|| {
                window.observe_window_visibility(move |visibility, _, cx| {
                    if visibility.is_visible() {
                        cx.notify(view);
                    }
                })
            });
            self.playback.sampled = None;
        } else {
            self.playback.wake = None;
        }
        let frame = self.playback.sample(self.target, now, reduced || !visible);
        if frame.is_still() {
            self.playback.beat = None;
        } else if self.playback.moves == Moves::OnHover {
            window.request_animation_frame();
        } else if self.playback.beat.is_none() {
            self.playback.beat = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(next_face_frame(now)).await;
                let _ = this.update(cx, |this, cx| {
                    this.playback.beat = None;
                    cx.notify();
                });
            }));
        }
        let (image, frame) = LiveAvatar::show(
            &mut self.playback.live,
            self.resolved,
            self.size,
            frame,
            window,
            cx,
        );
        let mut body = div()
            .id(SharedString::from(format!("portrait-{}", self.state_key)))
            .relative()
            .size_full()
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.playback.hovered = *hovered;
                cx.notify();
            }))
            .child(image);
        if let Some((presence, alpha)) = displayed_badge(&frame) {
            body = body.children(attention_badge(presence, self.size, alpha, cx));
        }
        body
    }
}

#[derive(IntoElement)]
struct PresenceAvatar {
    state_key: SharedString,
    resolved: ResolvedBotAvatar,
    size: f32,
    target: State,
    moves: Moves,
}

impl RenderOnce for PresenceAvatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_key = self.state_key.clone();
        let resolved = self.resolved;
        let size = self.size;
        let target = self.target;
        let moves = self.moves;
        let slot = window.use_keyed_state(state_key.clone(), cx, |window, cx| {
            let view = cx.new(|cx| {
                cx.on_release_in(window, |view: &mut PresenceAvatarView, window, cx| {
                    if let Some(live) = view.playback.live.take() {
                        live.release(window, cx);
                    }
                })
                .detach();
                let theme_sub = cx.observe_global::<crate::theme::RushTheme>(|_, cx| cx.notify());
                PresenceAvatarView {
                    state_key,
                    resolved,
                    size,
                    target,
                    playback: Playback {
                        moves,
                        ..Playback::default()
                    },
                    _theme_sub: theme_sub,
                }
            });
            AvatarViewSlot(view)
        });
        let view = slot.read(cx).0.clone();
        view.update(cx, |state, cx| {
            if state.resolved != resolved
                || state.size != size
                || state.target != target
                || state.playback.moves != moves
            {
                state.playback.moves = moves;
                state.resolved = resolved;
                state.size = size;
                state.target = target;
                // The window is being drawn, and what is notified now would wait for its next
                // draw, which a still face never asks for.
                let face = cx.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(face));
            }
        });
        view.cached(StyleRefinement::default().size_full())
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
    moves: Moves,
) -> AnyElement {
    let element_id: SharedString = element_id.into();
    let target = presence.portrait_state(work, agent);
    let bot_id = agent.map_or(id_hint, |a| a.id.as_str());
    let state_key = SharedString::from(format!("{element_id}:{bot_id}"));
    let resolved = resolve_shown_avatar(agent, id_hint);
    div()
        .id(element_id)
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(PresenceAvatar {
            state_key,
            resolved,
            size,
            target,
            moves,
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_is_idle_only_and_attention_tracks_interrupted_blends() {
        let mut player = Playback {
            moves: Moves::Always,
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
    fn long_hover_stays_in_the_greeting_and_yields_to_work() {
        let mut player = Playback {
            moves: Moves::Always,
            hovered: true,
            ..Playback::default()
        };
        let mut expected = Motion::default();
        let mut now = Instant::now();
        let step = Duration::from_millis(50);
        player.sample(State::Rest, now, false);
        expected.advance(State::Hello, 0., false);
        // A full 12 seconds of hover must match the greeting alone, frame for frame.
        for (hovered, activity, gesture, ticks) in [
            (true, State::Rest, State::Hello, 240),
            (true, State::Writing, State::Writing, 10),
            (false, State::Rest, State::Rest, 10),
        ] {
            player.hovered = hovered;
            for _ in 0..ticks {
                now += step;
                let moved = expected.advance(gesture, step.as_secs_f32(), false);
                let shown = if expected.settled() {
                    Frame::still(gesture)
                } else {
                    moved
                };
                assert_eq!(player.sample(activity, now, false), shown);
            }
        }
        assert!(expected.settled());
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

#[cfg(all(test, feature = "visual-snapshot"))]
mod window_tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    struct Page {
        presence: BotPresence,
        moves: Moves,
        faces: usize,
        drawn: usize,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn += 1;
            let face = |n: usize| {
                let (id, work) = (format!("face-{n}"), Default::default());
                render_presence_avatar(id, None, "main", 144., self.presence, work, self.moves)
            };
            div().children((0..self.faces).map(face))
        }
    }

    /// In how many of the next second's 50 frames the page is drawn.
    fn draws(page: &Entity<Page>, cx: &mut VisualTestContext) -> usize {
        let mut frame = || {
            let before = page.read_with(cx, |page, _| page.drawn);
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            cx.update(|window, cx| window.simulate_next_frame(cx));
            page.read_with(cx, |page, _| page.drawn) > before
        };
        (0..50).filter(|_| frame()).count()
    }

    #[gpui::test]
    fn a_page_rests_unless_a_bot_in_the_list_works_or_the_pointer_is_on_a_face(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let (page, cx) = cx.add_window_view(|_, _| Page {
            presence: BotPresence::Idle,
            moves: Moves::OnHover,
            faces: 1,
            drawn: 0,
        });
        let show = |presence, moves, faces, cx: &mut VisualTestContext| {
            page.update(cx, |page, cx| {
                (page.presence, page.moves, page.faces) = (presence, moves, faces);
                cx.notify();
            });
            cx.run_until_parked();
        };
        let move_pointer = |to: f32, cx: &mut VisualTestContext| {
            cx.simulate_mouse_move(gpui::point(px(to), px(to)), None, Modifiers::default());
        };
        // The pointer of a test window starts in its corner, on the face.
        move_pointer(400., cx);
        draws(&page, cx);
        for presence in [
            BotPresence::Idle,
            BotPresence::Thinking,
            BotPresence::Working,
            BotPresence::Waiting,
            BotPresence::Blocked,
            BotPresence::Done,
        ] {
            show(presence, Moves::OnHover, 1, cx);
            let drawn = draws(&page, cx);
            assert!(drawn <= 1, "{presence:?} moves by itself: {drawn}");
            assert_eq!(draws(&page, cx), 0, "{presence:?} moves by itself");
            move_pointer(72., cx);
            assert_eq!(draws(&page, cx), 50, "{presence:?} under the pointer");
            move_pointer(400., cx);
            draws(&page, cx);
            assert_eq!(draws(&page, cx), 0, "{presence:?} once the pointer left");
        }
        for faces in [1, 3] {
            show(BotPresence::Working, Moves::Always, faces, cx);
            let drawn = draws(&page, cx);
            assert!((28..=32).contains(&drawn), "{faces} at work: {drawn}");
        }
        show(BotPresence::Idle, Moves::Always, 3, cx);
        draws(&page, cx);
        assert_eq!(draws(&page, cx), 0, "after work");
    }
}
