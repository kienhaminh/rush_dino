//! Bot presence: what a bot is doing, told by its avatar instead of a separate indicator.
//!
//! Six states, the same set for every surface (roster, chat header, transcript): the avatar's
//! face and motion reassure first; hovering reveals the current step in words.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;

mod acting;
mod choreography;
mod gaze;
mod pacing;
mod transition;
use crate::models::{AgentActivity, AgentMood, AgentSummary, ConversationRun, ConversationState};
use crate::theme::{ActiveRushTheme as _, TYPE_SECONDARY};
use crate::views::chat::avatar::{AvatarPose, BotAvatarExpression};
pub use transition::render_presence_avatar;

/// Main waits on the operator only for its own questions. A teammate's question shows up in the
/// same chat but comes from the teammate's run; that teammate is the one waiting.
pub fn main_has_pending_question(state: &ConversationState) -> bool {
    let main_run = state.active_run.as_ref().map(|run| run.id.as_str());
    state
        .pending_input_requests
        .iter()
        .any(|req| req.run_id.is_none() || req.run_id.as_deref() == main_run)
}

/// How long a finished bot keeps its "done" face before settling back to idle.
pub const DONE_HOLD: Duration = Duration::from_secs(6);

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
    pub(super) fn of_main(
        app_state: &crate::state::AppState,
        main_agent: Option<&AgentSummary>,
    ) -> Self {
        let state = app_state.conversation_state.as_ref();
        if state.is_some_and(main_has_pending_question)
            || main_agent.is_some_and(|a| a.pending_approval_count > 0)
        {
            BotPresence::Waiting
        } else {
            BotPresence::of_run(
                state
                    .and_then(|s| s.active_run.as_ref())
                    .filter(|r| r.is_active() || r.is_failed()),
                Work::main(app_state).replying,
            )
        }
    }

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
                let has_tool = run
                    .active_tool
                    .as_deref()
                    .is_some_and(|t| !t.trim().is_empty());
                if has_tool || has_live_text || run.current_step().is_some() {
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
            // A pending question to the operator reads as waiting, as it does for Main.
            AgentMood::WaitingApproval => Self::Waiting,
            _ if agent.pending_approval_count > 0 => Self::Waiting,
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

    /// The short status set beside the avatar in the chat: the title of the plan step the bot
    /// is on, without the bot's name. Tool names stay in the hover so the line does not flicker
    /// with every tool call.
    pub fn status_line(self, step: Option<&str>) -> String {
        let step = step.map(str::trim).filter(|s| !s.is_empty());
        match self {
            Self::Idle => String::new(),
            Self::Thinking => step.unwrap_or("Thinking").to_owned(),
            Self::Working => step.unwrap_or("Working").to_owned(),
            Self::Waiting => "Waiting for your answer".to_owned(),
            Self::Blocked => "Needs you to continue".to_owned(),
            Self::Done => "Done".to_owned(),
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
        .map(|c| {
            if matches!(c, '_' | '-' | '.' | ':') {
                ' '
            } else {
                c
            }
        })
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
    /// The bot already showed Working in this busy stretch.
    worked: bool,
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
            worked: false,
            done_until: None,
        });
        if raw != BotPresence::Idle {
            // Once a run has started working it stays Working through the short gaps between
            // tool calls, instead of flipping back to Thinking each time.
            let worked = raw.is_busy() && entry.busy && entry.worked || raw == BotPresence::Working;
            let shown = if raw == BotPresence::Thinking && worked {
                BotPresence::Working
            } else {
                raw
            };
            *entry = Seen {
                busy: raw.is_busy(),
                worked,
                done_until: None,
            };
            return (shown, None);
        }
        if entry.busy {
            entry.busy = false;
            entry.worked = false;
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

/// The action that accompanies each expression in the roster and conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Idle: tilted to one side, looking off; faces the operator on hover.
    Rest,
    /// Play the species’ thinking loop beneath a thought bubble.
    Ponder,
    /// Scanning an open book with two passes and a page turn.
    Glance,
    /// The eyes follow the tip of a pencil as it writes on a sheet of paper.
    Writing,
    /// Other work keeps a gentle sway, with no misleading tool icon.
    Sway,
    /// Waiting or blocked: face the operator, with only a small breath and tilt.
    Still,
    /// Play the species’ celebration once, then hold its final expression.
    Celebrate,
}

/// Activity observed in the live run. Only a real tool name is shown in the tooltip.
#[derive(Clone, Copy, Default)]
pub struct Work<'a> {
    tool: Option<&'a str>,
    replying: bool,
}

impl<'a> Work<'a> {
    pub fn new(tool: Option<&'a str>, replying: bool) -> Self {
        Self {
            tool: tool.map(str::trim).filter(|name| !name.is_empty()),
            replying,
        }
    }

    pub(super) fn main(app: &'a crate::state::AppState) -> Self {
        let tool = app
            .conversation_state
            .as_ref()
            .and_then(|state| state.active_run.as_ref())
            .and_then(|run| run.active_tool.as_deref());
        Self::new(
            tool,
            app.live_draft.as_ref().is_some_and(|d| !d.text.is_empty()),
        )
    }

    fn activity(self, agent: Option<&AgentSummary>) -> Option<AgentActivity> {
        // A running tool takes precedence over partial text and the slower roster feed.
        if let Some(name) = self.tool {
            let contains = |words: &[&str]| {
                name.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| words.iter().any(|w| part.eq_ignore_ascii_case(w)))
            };
            return Some(if contains(&["write", "edit", "patch"]) {
                AgentActivity::Writing
            } else if name.eq_ignore_ascii_case("skill_load")
                || contains(&[
                    "search", "fetch", "browse", "read", "grep", "find", "lookup", "research",
                    "glob",
                ])
            {
                AgentActivity::Reading
            } else {
                AgentActivity::Other
            });
        }
        if self.replying {
            return Some(AgentActivity::Writing);
        }
        let agent = agent?;
        agent
            .activity
            .or_else(|| (agent.mood == AgentMood::Researching).then_some(AgentActivity::Reading))
    }
}

impl Motion {
    fn for_agent(presence: BotPresence, work: Work<'_>, agent: Option<&AgentSummary>) -> Self {
        match presence {
            BotPresence::Idle => Self::Rest,
            BotPresence::Thinking => Self::Ponder,
            BotPresence::Working => match work.activity(agent) {
                Some(AgentActivity::Reading) => Self::Glance,
                Some(AgentActivity::Writing) => Self::Writing,
                _ => Self::Sway,
            },
            BotPresence::Waiting | BotPresence::Blocked => Self::Still,
            BotPresence::Done => Self::Celebrate,
        }
    }

    #[cfg(test)]
    fn of(presence: BotPresence, tool: Option<&str>) -> Self {
        Self::for_agent(presence, Work::new(tool, false), None)
    }

    /// The face the motion wears over the presence's own (glancing uses arched eyes,
    /// swaying tall ones).
    fn expression(self, presence: BotPresence) -> Option<BotAvatarExpression> {
        match self {
            Self::Glance => Some(BotAvatarExpression::Excited),
            Self::Writing | Self::Sway => Some(BotAvatarExpression::Focused),
            _ => presence.expression(),
        }
    }

    /// Repeating background motion. Thinking and completion have their own timelines.
    fn cycle(self) -> Option<Duration> {
        match self {
            Self::Rest | Self::Ponder | Self::Celebrate => None,
            Self::Glance => Some(Duration::from_millis(3200)),
            Self::Writing | Self::Sway => Some(Duration::from_millis(4400)),
            Self::Still => Some(Duration::from_millis(5200)),
        }
    }

    /// The pose and vertical offset (px, negative = up) at `phase` in `0.0..1.0`. Poses move
    /// continuously with eased starts and stops.
    pub fn frame(self, phase: f32, rest: AvatarPose) -> (AvatarPose, f32) {
        use std::f32::consts::TAU;
        let straight = AvatarPose::default();
        // A slow breath: the body rises a little and settles, twice a cycle.
        let breath = |cycles: f32| -0.8 * (0.5 - 0.5 * (phase * cycles * TAU).cos());
        match self {
            Self::Rest => (rest, 0.0),
            Self::Glance | Self::Still => (straight, breath(1.0)),
            Self::Writing | Self::Sway => {
                let wave = (phase * 2.0 * TAU).sin();
                let pose = AvatarPose {
                    tilt_tenths: wave * 40.0,
                    ..straight
                };
                (pose, breath(2.0))
            }
            // Species-specific timelines are sampled by the transition layer.
            Self::Ponder | Self::Celebrate => (straight, 0.0),
        }
    }
}

/// Eases `t` in `0.0..=1.0` in and out.
fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// The resting pose: leaning to one side (which side follows the bot's id), eyes looking off
/// the way it leans.
pub fn rest_pose(bot_id: &str) -> AvatarPose {
    let right = crate::views::chat::avatar::hash_seed(bot_id) & 1 == 1;
    AvatarPose {
        tilt_tenths: if right { 70.0 } else { -70.0 },
        yaw: if right { 4.0 } else { -4.0 },
        eye_dx_tenths: if right { 20.0 } else { -20.0 },
        ..AvatarPose::default()
    }
}

/// How lit (`0.0..=1.0`) character `index` of `len` is as the shimmer band passes at `phase`.
pub fn shimmer_level(phase: f32, index: usize, len: usize) -> f32 {
    const WIDTH: f32 = 4.0;
    let center = phase * (len as f32 + 2.0 * WIDTH) - WIDTH;
    (1.0 - (index as f32 - center).abs() / WIDTH).max(0.0)
}

/// The transcript's "bot is on it" row: the bot's avatar in motion and a short status line
/// naming the plan step it is on. While the bot works, a band of light runs across the words
/// instead of a spinner; when it needs the operator, the line is set in the attention color.
/// The row keeps one height for the whole run, and the band keeps its pace when the words
/// change.
pub fn render_presence_row(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    presence: BotPresence,
    step: Option<&str>,
    work: Work<'_>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let element_id: SharedString = element_id.into();
    let bot_name = agent.map_or("Bot", |a| a.name.as_str()).to_owned();
    let (presence, _) = settle_presence(&element_id, presence);
    let hover_line = SharedString::from(presence.describe(&bot_name, work.tool));
    let status = SharedString::from(presence.status_line(step));
    let avatar = render_presence_avatar(
        SharedString::from(format!("{element_id}-avatar")),
        agent,
        id_hint,
        36.0,
        presence,
        work,
        false,
    );

    let line = if presence.needs_you() {
        div()
            .text_size(TYPE_SECONDARY)
            .line_height(px(18.0))
            .text_color(rush.attention)
            .child(status)
            .into_any_element()
    } else {
        let base = rush.text_subtle;
        let lit = rush.text;
        let text = status.clone();
        div()
            .id(SharedString::from(format!("{element_id}-status")))
            .text_size(TYPE_SECONDARY)
            .line_height(px(18.0))
            .text_color(base)
            .with_animation(
                SharedString::from(format!("{element_id}-shimmer")),
                Animation::new(Duration::from_millis(1800)).repeat(),
                move |this, phase| {
                    let len = text.chars().count();
                    let highlights =
                        text.char_indices()
                            .enumerate()
                            .filter_map(|(ix, (at, ch))| {
                                let level = shimmer_level(phase, ix, len);
                                (level > 0.0).then(|| {
                                    (
                                        at..at + ch.len_utf8(),
                                        HighlightStyle {
                                            color: Some(base.blend(lit.opacity(level))),
                                            ..Default::default()
                                        },
                                    )
                                })
                            });
                    this.child(
                        StyledText::new(text.clone())
                            .with_highlights(highlights.collect::<Vec<_>>()),
                    )
                },
            )
            .into_any_element()
    };

    let tip = hover_line.clone();
    div()
        .w_full()
        .child(
            gpui_component::h_flex()
                .id(element_id)
                .h(px(44.0))
                .items_center()
                .gap_2()
                .cursor_default()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(avatar)
                .when(presence != BotPresence::Idle, |this| this.child(line)),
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
            plan: Vec::new(),
        }
    }

    #[test]
    fn runs_map_onto_the_six_presence_states() {
        assert_eq!(BotPresence::of_run(None, false), BotPresence::Idle);
        assert_eq!(
            BotPresence::of_run(Some(&run("queued", None)), false),
            BotPresence::Thinking
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("running", None)), false),
            BotPresence::Thinking
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("running", Some("shell"))), false),
            BotPresence::Working
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("running", None)), true),
            BotPresence::Working
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("awaiting_input", None)), false),
            BotPresence::Waiting
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("awaiting_approval", None)), false),
            BotPresence::Blocked
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("failed", None)), false),
            BotPresence::Blocked
        );
        assert_eq!(
            BotPresence::of_run(Some(&run("completed", None)), false),
            BotPresence::Idle
        );
    }

    #[test]
    fn a_teammates_question_does_not_make_main_wait() {
        let request = |run_id: Option<&str>| -> crate::models::InputRequest {
            serde_json::from_value(serde_json::json!({
                "requestId": "q1",
                "runId": run_id,
                "payload": {"spec": {"title": "Continue?", "fields": []}},
            }))
            .expect("input request")
        };
        let mut state: ConversationState =
            serde_json::from_value(serde_json::json!({})).expect("empty state");
        assert!(!main_has_pending_question(&state));
        state.pending_input_requests = vec![request(Some("peer-run"))];
        assert!(!main_has_pending_question(&state));
        state.active_run = Some(run("awaiting_input", None));
        state.pending_input_requests = vec![request(Some("r1"))];
        assert!(main_has_pending_question(&state));
        state.pending_input_requests = vec![request(None)];
        assert!(main_has_pending_question(&state));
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
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Waiting);
        agent.pending_approval_count = 0;
        agent.mood = AgentMood::WaitingApproval;
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Waiting);
        assert!(BotPresence::of_peer(&agent, false).needs_you());
        agent.mood = AgentMood::Blocked;
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Blocked);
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
            assert!(
                !BotAvatarExpression::CALM.contains(&face),
                "{face:?} is a resting face"
            );
        }
        for (i, a) in faces.iter().enumerate() {
            for b in &faces[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn hover_names_the_current_tool_in_plain_words() {
        assert_eq!(
            BotPresence::Working.describe("Dino", Some("web_search")),
            "Dino is using web search"
        );
        assert_eq!(
            BotPresence::Working.describe("Dino", Some("  ")),
            "Dino is working"
        );
        assert_eq!(
            BotPresence::Thinking.describe("Dino", None),
            "Dino is thinking"
        );
    }

    #[test]
    fn a_finished_run_shows_done_briefly_then_settles_to_idle() {
        let mut memory = PresenceMemory::default();
        let t0 = Instant::now();
        assert_eq!(
            memory.settle("a", BotPresence::Idle, t0),
            (BotPresence::Idle, None)
        );
        assert_eq!(
            memory.settle("a", BotPresence::Working, t0).0,
            BotPresence::Working
        );

        let (shown, wake) = memory.settle("a", BotPresence::Idle, t0 + Duration::from_secs(1));
        assert_eq!(shown, BotPresence::Done);
        assert_eq!(wake, Some(DONE_HOLD));

        let mid = t0 + Duration::from_secs(3);
        assert_eq!(
            memory.settle("a", BotPresence::Idle, mid).0,
            BotPresence::Done
        );
        let after = t0 + Duration::from_secs(1) + DONE_HOLD;
        assert_eq!(
            memory.settle("a", BotPresence::Idle, after),
            (BotPresence::Idle, None)
        );
    }

    #[test]
    fn waiting_on_the_operator_is_not_followed_by_done() {
        let mut memory = PresenceMemory::default();
        let t0 = Instant::now();
        memory.settle("a", BotPresence::Waiting, t0);
        assert_eq!(
            memory.settle("a", BotPresence::Idle, t0).0,
            BotPresence::Idle
        );
    }

    #[test]
    fn each_presence_moves_its_own_way() {
        assert_eq!(Motion::of(BotPresence::Idle, None), Motion::Rest);
        assert_eq!(Motion::of(BotPresence::Thinking, None), Motion::Ponder);
        assert_eq!(
            Motion::of(BotPresence::Working, Some("web_search")),
            Motion::Glance
        );
        assert_eq!(
            Motion::of(BotPresence::Working, Some("fs.read_file")),
            Motion::Glance
        );
        assert_eq!(
            Motion::of(BotPresence::Working, Some("shell")),
            Motion::Sway
        );
        assert_eq!(Motion::of(BotPresence::Working, None), Motion::Sway);
        assert_eq!(Motion::of(BotPresence::Waiting, None), Motion::Still);
        assert_eq!(Motion::of(BotPresence::Done, None), Motion::Celebrate);
    }

    #[test]
    fn work_props_follow_the_live_tool_then_text_then_peer_activity() {
        for name in [
            "read",
            "glob",
            "grep",
            "web_fetch",
            "skill_load",
            "fs.Read_file",
        ] {
            assert_eq!(Motion::of(BotPresence::Working, Some(name)), Motion::Glance);
        }
        for name in ["write", "edit", "fs.write_file", "apply_patch"] {
            assert_eq!(
                Motion::of(BotPresence::Working, Some(name)),
                Motion::Writing
            );
        }
        for name in ["thread", "web_publish", "bash", "message_agent"] {
            assert_eq!(Motion::of(BotPresence::Working, Some(name)), Motion::Sway);
        }
        for (activity, expected) in [
            ("reading", Motion::Glance),
            ("writing", Motion::Writing),
            ("running", Motion::Sway),
            ("talking", Motion::Sway),
            ("future_activity", Motion::Sway),
        ] {
            let agent: AgentSummary = serde_json::from_value(serde_json::json!({
                "id": "peer", "name": "Peer", "mood": "focused", "activity": activity
            }))
            .unwrap();
            let motion =
                |p, tool, replying| Motion::for_agent(p, Work::new(tool, replying), Some(&agent));
            assert_eq!(
                motion(BotPresence::of_peer(&agent, false), None, false),
                expected
            );
            assert_eq!(
                motion(BotPresence::Working, Some("  "), true),
                Motion::Writing
            );
            assert_eq!(
                motion(BotPresence::Working, Some("read"), true),
                Motion::Glance
            );
            assert_eq!(
                motion(BotPresence::Working, Some("bash"), true),
                Motion::Sway
            );
            assert_eq!(motion(BotPresence::Waiting, None, true), Motion::Still);
        }
        let legacy: AgentSummary = serde_json::from_value(serde_json::json!({
            "id": "peer", "name": "Peer", "mood": "researching"
        }))
        .unwrap();
        assert_eq!(
            Motion::for_agent(BotPresence::Working, Work::default(), Some(&legacy)),
            Motion::Glance
        );
    }

    #[test]
    fn a_resting_bot_leans_and_looks_off_while_busy_ones_face_the_operator() {
        let rest = rest_pose("architect");
        assert_ne!(rest.tilt_tenths, 0.0);
        assert_eq!(rest.tilt_tenths.signum(), rest.eye_dx_tenths.signum());
        assert_eq!(Motion::Rest.frame(0.3, rest).0, rest);
        for motion in [Motion::Glance, Motion::Still] {
            for step in 0..20 {
                assert_eq!(
                    motion.frame(step as f32 / 20.0, rest).0.tilt_tenths,
                    0.0,
                    "{motion:?}"
                );
            }
        }
    }

    #[test]
    fn working_sways_gently() {
        let rest = AvatarPose::default();
        let tilt = |phase| Motion::Sway.frame(phase, rest).0.tilt_tenths;
        assert!((tilt(0.125) - 40.0).abs() < 0.01);
        assert!((tilt(0.375) + 40.0).abs() < 0.01);
        assert!((tilt(0.124) - tilt(0.125)).abs() < 0.01);
        assert!((tilt(0.126) - tilt(0.125)).abs() < 0.01);
    }

    #[test]
    fn rex_celebration_anticipates_rebounds_and_settles() {
        let at = |ms| {
            let action = choreography::sample(
                crate::views::chat::avatar::BotAvatarShape::Rex,
                Motion::Celebrate,
                Duration::from_millis(ms),
                0,
                false,
            )
            .unwrap();
            (action.pose, action.y)
        };
        assert_eq!(at(0), (AvatarPose::default(), 0.0));
        assert!(at(320).1 > 0.0 && at(320).0.pitch > 0.0);
        assert!(at(750).1 < -3.0 && at(750).0.pitch < 0.0);
        assert!(at(1130).1 > 0.0 && at(1450).1 < 0.0);
        assert_eq!(at(2000), (AvatarPose::default(), 0.0));
    }

    #[test]
    fn motion_steps_finely_and_eases_so_it_reads_smooth() {
        let rest = rest_pose("reviewer");
        // Between two neighbouring 60 fps frames no pose jumps more than a small step.
        for motion in [Motion::Glance, Motion::Sway] {
            let frames = (motion.cycle().unwrap().as_secs_f32() * 60.0) as usize;
            for i in 1..frames {
                let a = motion.frame((i - 1) as f32 / frames as f32, rest).0;
                let b = motion.frame(i as f32 / frames as f32, rest).0;
                let turn = (b.tilt_tenths - a.tilt_tenths)
                    .rem_euclid(3600.0)
                    .min((a.tilt_tenths - b.tilt_tenths).rem_euclid(3600.0));
                assert!(
                    turn <= 16.0,
                    "{motion:?} frame {i}: tilt {} -> {}",
                    a.tilt_tenths,
                    b.tilt_tenths
                );
                assert!(
                    (b.eye_dx_tenths - a.eye_dx_tenths).abs() <= 10.0,
                    "{motion:?} frame {i}"
                );
            }
        }
    }

    #[test]
    fn the_shimmer_band_crosses_the_whole_line() {
        let len = 12;
        assert!(
            (0..len).all(|i| shimmer_level(0.0, i, len) < 0.01),
            "starts off the left edge"
        );
        assert!(
            (0..len).all(|i| shimmer_level(1.0, i, len) < 0.01),
            "ends off the right edge"
        );
        let mid: Vec<f32> = (0..len).map(|i| shimmer_level(0.5, i, len)).collect();
        assert!(mid[len / 2] > 0.7 && mid[0] < 0.01);
    }

    #[test]
    fn the_status_line_names_the_step_without_the_bot() {
        assert_eq!(BotPresence::Thinking.status_line(None), "Thinking");
        assert_eq!(BotPresence::Thinking.status_line(Some("  ")), "Thinking");
        assert_eq!(
            BotPresence::Working.status_line(Some(" Đọc code chat ")),
            "Đọc code chat"
        );
        assert_eq!(BotPresence::Working.status_line(None), "Working");
        assert_eq!(
            BotPresence::Waiting.status_line(Some("Đọc code chat")),
            "Waiting for your answer"
        );
        assert_eq!(BotPresence::Idle.status_line(None), "");
    }

    #[test]
    fn a_run_with_a_plan_works_on_its_current_step() {
        let mut planned = run("running", None);
        planned.plan = vec![
            crate::models::RunPlanStep {
                title: "Read the code".into(),
                status: "done".into(),
            },
            crate::models::RunPlanStep {
                title: "Fix the bug".into(),
                status: "in_progress".into(),
            },
            crate::models::RunPlanStep {
                title: "Run tests".into(),
                status: "pending".into(),
            },
        ];
        assert_eq!(planned.current_step(), Some("Fix the bug"));
        assert_eq!(
            BotPresence::of_run(Some(&planned), false),
            BotPresence::Working
        );
        planned.plan[1].status = "done".into();
        assert_eq!(
            planned.current_step(),
            Some("Run tests"),
            "falls back to the next open step"
        );
        planned.plan[2].status = "done".into();
        assert_eq!(planned.current_step(), None);
    }

    #[test]
    fn a_working_run_does_not_flip_back_to_thinking_between_tools() {
        let mut memory = PresenceMemory::default();
        let t0 = Instant::now();
        assert_eq!(
            memory.settle("a", BotPresence::Thinking, t0).0,
            BotPresence::Thinking
        );
        assert_eq!(
            memory.settle("a", BotPresence::Working, t0).0,
            BotPresence::Working
        );
        assert_eq!(
            memory.settle("a", BotPresence::Thinking, t0).0,
            BotPresence::Working
        );
        assert_eq!(
            memory.settle("a", BotPresence::Working, t0).0,
            BotPresence::Working
        );
        // A question to the operator ends the stretch; the next turn thinks again first.
        assert_eq!(
            memory.settle("a", BotPresence::Waiting, t0).0,
            BotPresence::Waiting
        );
        assert_eq!(
            memory.settle("a", BotPresence::Thinking, t0).0,
            BotPresence::Thinking
        );
    }
}
