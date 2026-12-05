//! Bot presence: what a bot is doing, told by its avatar instead of a separate indicator.
//!
//! Six states, the same set for every surface (roster, chat header, transcript): the avatar's
//! face and motion reassure first; hovering reveals the current step in words.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;

use crate::models::{AgentMood, AgentSummary, ConversationRun};
use crate::theme::{ActiveRushTheme as _, RADIUS_PILL};
use crate::views::chat::avatar::{BotAvatarExpression, render_bot_avatar_as, resolve_bot_avatar};

/// How long a finished bot keeps its "done" face before settling back to idle.
pub const DONE_HOLD: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotPresence {
    /// Nothing running: the bot's own resting face, still.
    Idle,
    /// A run started but has not picked a tool or written anything yet.
    Thinking,
    /// Using a tool or writing its reply.
    Working,
    /// Asked the operator something and waits for the answer.
    Waiting,
    /// Cannot go on without the operator: an approval, or the run failed.
    Blocked,
    /// Just finished; held for [`DONE_HOLD`].
    Done,
}

impl BotPresence {
    /// Presence of a run seen from its conversation state.
    pub fn of_run(run: Option<&ConversationRun>, has_live_text: bool) -> Self {
        let Some(run) = run else {
            return Self::Idle;
        };
        match run.state.as_str() {
            "awaiting_input" => Self::Waiting,
            "awaiting_approval" | "failed" => Self::Blocked,
            "queued" => Self::Thinking,
            "running" => {
                let has_tool = run.active_tool.as_deref().is_some_and(|t| !t.trim().is_empty());
                if has_tool || has_live_text {
                    Self::Working
                } else {
                    Self::Thinking
                }
            }
            _ => Self::Idle,
        }
    }

    /// Presence of a peer bot from its server-reported mood, approvals it waits on, and
    /// whether a message to it is being worked on.
    pub fn of_peer(agent: &AgentSummary, has_message_in_progress: bool) -> Self {
        match agent.mood {
            AgentMood::Blocked => Self::Blocked,
            AgentMood::WaitingApproval => Self::Blocked,
            _ if agent.pending_approval_count > 0 => Self::Blocked,
            AgentMood::Focused | AgentMood::Researching | AgentMood::Collaborating => Self::Working,
            AgentMood::Idle if has_message_in_progress => Self::Working,
            AgentMood::Idle => Self::Idle,
        }
    }

    /// The run is still going (the bot is busy, not resting or waiting on the operator).
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Thinking | Self::Working)
    }

    /// The bot needs the operator: shown as a badge, a channel separate from the face.
    pub fn needs_you(self) -> bool {
        matches!(self, Self::Waiting | Self::Blocked)
    }

    /// The face this state wears, or `None` to keep the bot's own resting face. None of them
    /// is a resting face, so a busy bot never looks idle.
    pub fn expression(self) -> Option<BotAvatarExpression> {
        match self {
            Self::Idle => None,
            Self::Thinking => Some(BotAvatarExpression::Confused),
            Self::Working => Some(BotAvatarExpression::Excited),
            Self::Waiting => Some(BotAvatarExpression::Surprised),
            Self::Blocked => Some(BotAvatarExpression::Sad),
            Self::Done => Some(BotAvatarExpression::Laughing),
        }
    }

    /// One line for the hover: what the bot is doing right now.
    pub fn describe(self, bot_name: &str, active_tool: Option<&str>) -> String {
        match self {
            Self::Idle => bot_name.to_owned(),
            Self::Thinking => format!("{bot_name} is thinking"),
            Self::Working => match active_tool.map(str::trim).filter(|t| !t.is_empty()) {
                Some(tool) => format!("{bot_name} is using {}", humanize_tool(tool)),
                None => format!("{bot_name} is working"),
            },
            Self::Waiting => format!("{bot_name} is waiting for your answer"),
            Self::Blocked => format!("{bot_name} needs you to continue"),
            Self::Done => format!("{bot_name} is done"),
        }
    }
}

/// `web_search` / `fs.read-file` → `web search` / `fs read file`.
pub fn humanize_tool(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| if matches!(c, '_' | '-' | '.' | ':') { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Remembers which bots were busy so that a run that just ended shows [`BotPresence::Done`]
/// for [`DONE_HOLD`] instead of snapping straight back to idle.
#[derive(Debug, Default)]
pub struct PresenceMemory {
    seen: HashMap<String, Seen>,
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    busy: bool,
    done_until: Option<Instant>,
}

impl PresenceMemory {
    /// The presence to show for `bot_id`, and how long until it changes on its own (a "done"
    /// face expiring) so the caller can schedule one repaint.
    pub fn settle(
        &mut self,
        bot_id: &str,
        raw: BotPresence,
        now: Instant,
    ) -> (BotPresence, Option<Duration>) {
        let entry = self.seen.entry(bot_id.to_owned()).or_insert(Seen {
            busy: false,
            done_until: None,
        });
        if raw != BotPresence::Idle {
            *entry = Seen {
                busy: raw.is_busy(),
                done_until: None,
            };
            return (raw, None);
        }
        if entry.busy {
            entry.busy = false;
            entry.done_until = Some(now + DONE_HOLD);
        }
        match entry.done_until {
            Some(until) if until > now => (BotPresence::Done, Some(until - now)),
            _ => {
                entry.done_until = None;
                (BotPresence::Idle, None)
            }
        }
    }
}

static MEMORY: OnceLock<Mutex<PresenceMemory>> = OnceLock::new();

/// [`PresenceMemory::settle`] on the app-wide memory, keyed by surface + bot so separate
/// surfaces each get their own "done" moment.
pub fn settle_presence(key: &str, raw: BotPresence) -> (BotPresence, Option<Duration>) {
    let memory = MEMORY.get_or_init(|| Mutex::new(PresenceMemory::default()));
    match memory.lock() {
        Ok(mut guard) => guard.settle(key, raw, Instant::now()),
        Err(_) => (raw, None),
    }
}

/// Repaint `cx`'s view once a settled presence changes on its own (a "done" face expiring).
pub fn repaint_after<V: 'static>(wake: Option<Duration>, cx: &mut gpui::Context<V>) {
    if let Some(wake) = wake {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wake).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

/// Vertical offset (px, negative = up) of the presence motion at `phase` in `0.0..1.0`.
/// Thinking floats slowly, working bobs in a quicker steady beat, done hops once.
pub fn motion_offset(presence: BotPresence, phase: f32) -> f32 {
    let wave = (phase * std::f32::consts::TAU).sin();
    match presence {
        BotPresence::Thinking => -1.5 * (0.5 + 0.5 * wave),
        BotPresence::Working => -wave.abs(),
        BotPresence::Done => -3.0 * (phase * std::f32::consts::PI).sin(),
        BotPresence::Idle | BotPresence::Waiting | BotPresence::Blocked => 0.0,
    }
}

fn motion_period(presence: BotPresence) -> Option<(Duration, bool)> {
    match presence {
        BotPresence::Thinking => Some((Duration::from_millis(2400), true)),
        BotPresence::Working => Some((Duration::from_millis(1100), true)),
        BotPresence::Done => Some((Duration::from_millis(520), false)),
        BotPresence::Idle | BotPresence::Waiting | BotPresence::Blocked => None,
    }
}

/// The face an idle bot turns to the operator on hover: attentive, or happy if attentive is
/// already its resting face.
pub fn hover_face(resting: BotAvatarExpression) -> BotAvatarExpression {
    if resting == BotAvatarExpression::Attentive {
        BotAvatarExpression::Happy
    } else {
        BotAvatarExpression::Attentive
    }
}

/// A bot avatar that wears its presence: the state's face, its motion, and a small badge
/// when the bot needs the operator. `hover_face` swaps an idle avatar to face the operator
/// while its `group` is hovered.
pub fn render_presence_avatar(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size_px: f32,
    presence: BotPresence,
    hover_group: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let element_id: SharedString = element_id.into();
    let face = render_bot_avatar_as(agent, id_hint, size_px, presence.expression(), cx);

    let mut body = div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .child(div().absolute().top_0().left_0().child(face));

    if let (BotPresence::Idle, Some(group)) = (presence, hover_group) {
        // Turn to the operator on hover: a second face fades in over the resting one.
        let resting = resolve_bot_avatar(
            agent.map_or(id_hint, |a| a.id.as_str()),
            agent.and_then(|a| a.avatar.as_ref()),
        )
        .expression;
        let facing = render_bot_avatar_as(agent, id_hint, size_px, Some(hover_face(resting)), cx);
        body = body.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .opacity(0.0)
                .group_hover(group, |s| s.opacity(1.0))
                .child(facing),
        );
    }

    if presence.needs_you() {
        let dot = (size_px * 0.3).clamp(7.0, 12.0);
        body = body.child(
            div()
                .absolute()
                .right(px(-1.0))
                .top(px(-1.0))
                .size(px(dot))
                .rounded(RADIUS_PILL)
                .border_2()
                .border_color(rush.surface)
                .bg(rush.attention_fill),
        );
    }

    let moving = div().id(element_id.clone()).relative().child(body);
    match motion_period(presence) {
        Some((period, repeat)) => {
            let animation = Animation::new(period);
            let animation = if repeat { animation.repeat() } else { animation };
            moving
                .with_animation(
                    SharedString::from(format!("{element_id}-{presence:?}")),
                    animation,
                    move |this, phase| this.top(px(motion_offset(presence, phase))),
                )
                .into_any_element()
        }
        None => moving.into_any_element(),
    }
}

/// The transcript's "bot is on it" row: the bot's avatar in motion. The words wait behind a
/// hover, except when the bot needs the operator, which is always spelled out.
pub fn render_presence_row(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    presence: BotPresence,
    active_tool: Option<&str>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let element_id: SharedString = element_id.into();
    let bot_name = agent.map_or("Bot", |a| a.name.as_str()).to_owned();
    let hover_line = SharedString::from(presence.describe(&bot_name, active_tool));
    let avatar = render_presence_avatar(
        SharedString::from(format!("{element_id}-avatar")),
        agent,
        id_hint,
        28.0,
        presence,
        None,
        cx,
    );

    let tip = hover_line.clone();
    div()
        .w_full()
        .child(
            gpui_component::h_flex()
                .id(element_id)
                .h(px(36.0))
                .items_center()
                .gap_2()
                .cursor_default()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(avatar)
                .when(presence.needs_you(), |this| {
                    this.child(
                        div()
                            .text_size(crate::theme::TYPE_SECONDARY)
                            .line_height(px(18.0))
                            .text_color(rush.attention)
                            .child(hover_line),
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(state: &str, tool: Option<&str>) -> ConversationRun {
        ConversationRun {
            id: "r1".into(),
            state: state.into(),
            error: None,
            title: None,
            active_tool: tool.map(str::to_owned),
            provider: None,
            model: None,
            conversation_id: None,
            abort_requested: None,
            trace_id: None,
        }
    }

    #[test]
    fn runs_map_onto_the_six_presence_states() {
        assert_eq!(BotPresence::of_run(None, false), BotPresence::Idle);
        assert_eq!(BotPresence::of_run(Some(&run("queued", None)), false), BotPresence::Thinking);
        assert_eq!(BotPresence::of_run(Some(&run("running", None)), false), BotPresence::Thinking);
        assert_eq!(
            BotPresence::of_run(Some(&run("running", Some("shell"))), false),
            BotPresence::Working
        );
        assert_eq!(BotPresence::of_run(Some(&run("running", None)), true), BotPresence::Working);
        assert_eq!(
            BotPresence::of_run(Some(&run("awaiting_input", None)), false),
            BotPresence::Waiting
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("awaiting_approval", None)), false),
            BotPresence::Blocked
        );
        assert_eq!(BotPresence::of_run(Some(&run("failed", None)), false), BotPresence::Blocked);
        assert_eq!(BotPresence::of_run(Some(&run("completed", None)), false), BotPresence::Idle);
    }

    #[test]
    fn peers_read_their_mood_and_approvals() {
        let mut agent: AgentSummary =
            serde_json::from_value(serde_json::json!({"id": "reviewer", "name": "Reviewer"}))
                .expect("minimal agent");
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Idle);
        assert_eq!(BotPresence::of_peer(&agent, true), BotPresence::Working);
        agent.mood = AgentMood::Researching;
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Working);
        agent.pending_approval_count = 1;
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Blocked);
        agent.pending_approval_count = 0;
        agent.mood = AgentMood::WaitingApproval;
        assert!(BotPresence::of_peer(&agent, false).needs_you());
    }

    #[test]
    fn only_waiting_and_blocked_raise_the_needs_you_badge() {
        for p in [
            BotPresence::Idle,
            BotPresence::Thinking,
            BotPresence::Working,
            BotPresence::Done,
        ] {
            assert!(!p.needs_you(), "{p:?}");
        }
        assert!(BotPresence::Waiting.needs_you());
        assert!(BotPresence::Blocked.needs_you());
    }

    #[test]
    fn idle_keeps_the_bots_own_face_and_each_other_state_has_a_distinct_one() {
        assert_eq!(BotPresence::Idle.expression(), None);
        let faces = [
            BotPresence::Thinking,
            BotPresence::Working,
            BotPresence::Waiting,
            BotPresence::Blocked,
            BotPresence::Done,
        ]
        .map(|p| p.expression().expect("non-idle states change the face"));
        for face in faces {
            assert!(!BotAvatarExpression::CALM.contains(&face), "{face:?} is a resting face");
        }
        for (i, a) in faces.iter().enumerate() {
            for b in &faces[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn hover_turns_an_idle_bot_to_a_face_other_than_its_own() {
        for resting in BotAvatarExpression::CALM {
            assert_ne!(hover_face(resting), resting);
        }
    }

    #[test]
    fn hover_names_the_current_tool_in_plain_words() {
        assert_eq!(
            BotPresence::Working.describe("Dino", Some("web_search")),
            "Dino is using web search"
        );
        assert_eq!(BotPresence::Working.describe("Dino", Some("  ")), "Dino is working");
        assert_eq!(BotPresence::Thinking.describe("Dino", None), "Dino is thinking");
    }

    #[test]
    fn a_finished_run_shows_done_briefly_then_settles_to_idle() {
        let mut memory = PresenceMemory::default();
        let t0 = Instant::now();
        assert_eq!(memory.settle("a", BotPresence::Idle, t0), (BotPresence::Idle, None));
        assert_eq!(memory.settle("a", BotPresence::Working, t0).0, BotPresence::Working);

        let (shown, wake) = memory.settle("a", BotPresence::Idle, t0 + Duration::from_secs(1));
        assert_eq!(shown, BotPresence::Done);
        assert_eq!(wake, Some(DONE_HOLD));

        let mid = t0 + Duration::from_secs(3);
        assert_eq!(memory.settle("a", BotPresence::Idle, mid).0, BotPresence::Done);
        let after = t0 + Duration::from_secs(1) + DONE_HOLD;
        assert_eq!(memory.settle("a", BotPresence::Idle, after), (BotPresence::Idle, None));
    }

    #[test]
    fn waiting_on_the_operator_is_not_followed_by_done() {
        let mut memory = PresenceMemory::default();
        let t0 = Instant::now();
        memory.settle("a", BotPresence::Waiting, t0);
        assert_eq!(memory.settle("a", BotPresence::Idle, t0).0, BotPresence::Idle);
    }

    #[test]
    fn only_moving_states_move_and_resting_offsets_stay_at_zero() {
        for phase in [0.0, 0.25, 0.5, 0.75] {
            assert_eq!(motion_offset(BotPresence::Idle, phase), 0.0);
            assert_eq!(motion_offset(BotPresence::Waiting, phase), 0.0);
            assert_eq!(motion_offset(BotPresence::Blocked, phase), 0.0);
            for p in [BotPresence::Thinking, BotPresence::Working, BotPresence::Done] {
                let y = motion_offset(p, phase);
                assert!((-3.0..=0.0).contains(&y), "{p:?} at {phase}: {y}");
            }
        }
        assert!(motion_offset(BotPresence::Thinking, 0.25) < -1.0);
        assert!(motion_offset(BotPresence::Done, 0.5) < -2.9);
    }
}
