//! Bot status and activity. The inspector and any working bot row in the sidebar animate
//! live mascots; other resting views show a still portrait and retain attention badges.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::tooltip::Tooltip;

mod transition;
use crate::models::{AgentActivity, AgentMood, AgentSummary, ConversationRun};
use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme as _, TYPE_SECONDARY};
use crate::views::chat::message_row::{MESSAGE_AVATAR_SIZE, MESSAGE_GUTTER_GAP};
use rushdino_dino::portrait::State;
pub(super) use transition::static_presence_avatar;
pub(crate) use transition::{Moves, render_presence_avatar};

/// How long a finished bot keeps its "done" face before settling back to idle.
pub const DONE_HOLD: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotPresence {
    /// Nothing running. Show the bot's saved resting expression.
    Idle,
    /// A run started but has not picked a tool or written anything yet.
    Thinking,
    /// Using a tool, reporting a status, or writing its reply.
    Working,
    /// Just finished; held for [`DONE_HOLD`].
    Done,
}

impl BotPresence {
    pub(crate) fn of_main(
        app_state: &crate::state::AppState,
        _main_agent: Option<&AgentSummary>,
    ) -> Self {
        if app_state.main_status_held(Instant::now()) {
            return Self::Idle;
        }
        let state = app_state.conversation_state.as_ref();
        BotPresence::of_run(
            state
                .and_then(|s| s.active_run.as_ref())
                .filter(|r| r.state == "running"),
            Work::main(app_state).replying,
        )
    }

    /// Presence of a run seen from its conversation state.
    pub fn of_run(run: Option<&ConversationRun>, has_live_text: bool) -> Self {
        let Some(run) = run else {
            return Self::Idle;
        };
        if run.state != "running" {
            return Self::Idle;
        }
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

    /// Presence of a peer bot from its server-reported mood and whether a message to it is
    /// being worked on.
    pub fn of_peer(agent: &AgentSummary, has_message_in_progress: bool) -> Self {
        match agent.mood {
            AgentMood::Focused | AgentMood::Researching | AgentMood::Collaborating => Self::Working,
            AgentMood::Idle if has_message_in_progress => Self::Working,
            _ => Self::Idle,
        }
    }

    /// The run is still going (the bot is busy, not resting).
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Thinking | Self::Working)
    }

    /// The short status set beside the avatar in the chat: the bot's current `update_status`
    /// line, without the bot's name. Tool names stay in the hover so the line does not flicker
    /// with every tool call.
    pub fn status_line(self, step: Option<&str>) -> String {
        let step = step.map(str::trim).filter(|s| !s.is_empty());
        match self {
            Self::Idle => String::new(),
            Self::Thinking => step.unwrap_or("Thinking").to_owned(),
            Self::Working => step.unwrap_or("Working").to_owned(),
            Self::Done => "Done".to_owned(),
        }
    }

    /// Status line used while working: prefers the bot's explicit `update_status` line, and
    /// falls back to the active tool, live streaming reply, or peer activity when none is set.
    pub fn status_line_with_work(
        self,
        step: Option<&str>,
        work: Work<'_>,
        agent: Option<&AgentSummary>,
    ) -> String {
        let step = step.map(str::trim).filter(|s| !s.is_empty());
        if matches!(self, Self::Thinking | Self::Working)
            && let Some(step) = step
        {
            return step.to_owned();
        }
        if self == Self::Working {
            if let Some(tool) = work.tool.map(str::trim).filter(|t| !t.is_empty())
                && !matches!(tool, "update_status" | "tool_search")
            {
                return tool_status_label(tool);
            }
            if work.replying {
                return "Writing reply".to_owned();
            }
            if let Some(activity) = agent.and_then(|a| a.activity) {
                return match activity {
                    AgentActivity::Searching => "Searching".to_owned(),
                    AgentActivity::Reading => "Reading".to_owned(),
                    AgentActivity::Writing => "Writing".to_owned(),
                    AgentActivity::Talking => "Coordinating".to_owned(),
                    AgentActivity::Other => "Working".to_owned(),
                };
            }
            return "Working".to_owned();
        }
        self.status_line(step)
    }

    /// Let the animated avatar and thinking dots indicate activity until the bot reports a step.
    pub(super) fn chat_status(
        self,
        step: Option<&str>,
        work: Work<'_>,
        agent: Option<&AgentSummary>,
    ) -> Option<String> {
        if self == Self::Idle
            || (self == Self::Thinking && step.is_none_or(|s| s.trim().is_empty()))
        {
            return None;
        }
        Some(self.status_line_with_work(step, work, agent))
    }

    /// One line for the hover: what the bot is doing right now.
    pub fn describe(self, bot_name: &str, active_tool: Option<&str>) -> String {
        match self {
            Self::Idle | Self::Thinking => bot_name.to_owned(),
            Self::Working => match active_tool.map(str::trim).filter(|t| !t.is_empty()) {
                Some(tool) => format!("{bot_name} is using {}", humanize_tool(tool)),
                None => format!("{bot_name} is working"),
            },
            Self::Done => format!("{bot_name} is done"),
        }
    }
}

fn tool_status_label(tool: &str) -> String {
    match tool.trim() {
        "web_search" => "Searching the web".to_owned(),
        "web_fetch" | "browser_user" | "browser" => "Checking a web page".to_owned(),
        "computer_use" => "Controlling your Mac".to_owned(),
        "history" | "channel_history" => "Reading messages".to_owned(),
        "skills" | "skill_load" => "Checking skills".to_owned(),
        "read" | "read_file" | "glob" | "grep" | "view_image" | "context_source" => {
            "Reading files".to_owned()
        }
        "edit" | "write" | "write_file" => "Editing files".to_owned(),
        "video" => "Working on a video".to_owned(),
        "bash" => "Running a command".to_owned(),
        "send_user" => "Sending a message".to_owned(),
        "preview_html" | "generate_image" => "Building visual".to_owned(),
        "team" | "task" => "Coordinating with team".to_owned(),
        "memory" => "Checking memory".to_owned(),
        other => format!("Using {}", humanize_tool(other)),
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

    pub(crate) fn main(app: &'a crate::state::AppState) -> Self {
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

    fn portrait_state(self, agent: Option<&AgentSummary>) -> State {
        // A running tool takes precedence over partial text and the slower roster feed.
        if let Some(name) = self.tool {
            let contains = |words: &[&str]| {
                name.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| words.iter().any(|w| part.eq_ignore_ascii_case(w)))
            };
            let named = |tools: &[&str]| tools.iter().any(|tool| name.eq_ignore_ascii_case(tool));
            return if contains(&["write", "edit", "patch"]) {
                State::Writing
            } else if contains(&["search", "grep", "find", "lookup", "research", "glob"]) {
                State::Searching
            } else if contains(&["fetch", "browse", "read"])
                || named(&[
                    "skill_load",
                    "view_image",
                    "context_source",
                    "channel_history",
                ])
            {
                State::Reading
            } else if named(&["team", "task", "send_user", "channel_send"]) {
                State::Collaborating
            } else {
                State::Focused
            };
        }
        if self.replying {
            return State::Writing;
        }
        // Older servers group searches and reads under "reading".
        let Some(agent) = agent else {
            return State::Focused;
        };
        match agent.activity {
            Some(AgentActivity::Searching) => State::Searching,
            Some(AgentActivity::Reading) => State::Reading,
            Some(AgentActivity::Writing) => State::Writing,
            Some(AgentActivity::Talking) => State::Collaborating,
            _ if agent.mood == AgentMood::Collaborating => State::Collaborating,
            None if agent.mood == AgentMood::Researching => State::Reading,
            _ => State::Focused,
        }
    }
}

impl BotPresence {
    fn portrait_state(self, work: Work<'_>, agent: Option<&AgentSummary>) -> State {
        match self {
            Self::Idle => State::Rest,
            Self::Thinking => State::Thinking,
            Self::Working => work.portrait_state(agent),
            Self::Done => State::Done,
        }
    }
}

/// A single line in the same gutter as the bot's replies.
pub(super) const STATUS_HEIGHT: gpui::Pixels = px(MESSAGE_AVATAR_SIZE + 12.0);

#[allow(clippy::too_many_arguments)]
pub fn render_pinned_status_bar(
    element_id: impl Into<SharedString>,
    agent: Option<&AgentSummary>,
    id_hint: &str,
    presence: BotPresence,
    step: Option<&str>,
    work: Work<'_>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let element_id: SharedString = element_id.into();
    let bot_name = agent.map_or("Bot", |a| a.name.as_str()).to_owned();
    let (presence, _) = settle_presence(&element_id, presence);
    let hover_line = SharedString::from(presence.describe(&bot_name, work.tool));
    let status = presence.chat_status(step, work, agent);
    let avatar = if presence.is_busy() {
        render_presence_avatar(
            "chat-status-face",
            agent,
            id_hint,
            MESSAGE_AVATAR_SIZE,
            presence,
            work,
            Moves::Always,
        )
    } else {
        static_presence_avatar(agent, id_hint, MESSAGE_AVATAR_SIZE, presence, cx)
    };
    let line = match status {
        Some(status) if presence.is_busy() => Some(crate::theme::live_label(status, &rush)),
        None if presence.is_busy() => Some(crate::theme::thinking_dots(
            format!("chat-status-thinking-{element_id}"),
            TYPE_SECONDARY,
            &rush,
        )),
        Some(status) => Some(
            div()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(status),
        ),
        None => None,
    };
    gpui_component::h_flex()
        .id(element_id)
        .w_full()
        .min_w_0()
        .h(STATUS_HEIGHT)
        .px_2p5()
        .items_center()
        .gap(px(MESSAGE_GUTTER_GAP))
        .cursor_default()
        .tooltip(move |window, cx| Tooltip::new(hover_line.clone()).build(window, cx))
        .child(avatar)
        .child(gpui_component::h_flex().flex_1().min_w_0().children(line))
        .children(trailing)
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
    fn bot_presence_of_run_maps_run_state_tool_and_replying() {
        assert_eq!(BotPresence::of_run(None, false), BotPresence::Idle);
        assert_eq!(
            BotPresence::of_run(Some(&run("queued", None)), false),
            BotPresence::Idle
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
            BotPresence::of_run(Some(&run("completed", None)), false),
            BotPresence::Idle
        );
    }

    #[test]
    fn bot_presence_of_peer_reflects_mood_and_pending_approvals() {
        let mut agent: AgentSummary =
            serde_json::from_value(serde_json::json!({"id": "reviewer", "name": "Reviewer"}))
                .expect("minimal agent");
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Idle);
        assert_eq!(BotPresence::of_peer(&agent, true), BotPresence::Working);
        agent.mood = AgentMood::Researching;
        assert_eq!(BotPresence::of_peer(&agent, false), BotPresence::Working);
    }

    #[test]
    fn bot_presence_describe_formats_tool_name_and_fallbacks() {
        assert_eq!(
            BotPresence::Working.describe("Dino", Some("web_search")),
            "Dino is using web search"
        );
        assert_eq!(
            BotPresence::Working.describe("Dino", Some("  ")),
            "Dino is working"
        );
        assert_eq!(BotPresence::Thinking.describe("Dino", None), "Dino");
    }

    #[test]
    fn presence_memory_holds_done_briefly_after_work_then_settles_idle() {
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
    fn portrait_state_prioritizes_live_tool_then_replying_then_peer_activity() {
        for name in [
            "glob",
            "grep",
            "skill_search",
            "tool_search",
            "fs.Find_file",
        ] {
            assert_eq!(
                BotPresence::Working.portrait_state(Work::new(Some(name), true), None),
                State::Searching
            );
        }
        for name in ["read", "web_fetch", "skill_load", "fs.Read_file"] {
            assert_eq!(
                BotPresence::Working.portrait_state(Work::new(Some(name), false), None),
                State::Reading
            );
        }
        for name in ["write", "edit", "fs.write_file", "apply_patch"] {
            assert_eq!(
                BotPresence::Working.portrait_state(Work::new(Some(name), false), None),
                State::Writing
            );
        }
        for name in ["team", "task", "send_user", "channel_send"] {
            assert_eq!(
                BotPresence::Working.portrait_state(Work::new(Some(name), true), None),
                State::Collaborating
            );
        }
        for name in ["thread", "web_publish", "bash", "researcher"] {
            assert_eq!(
                BotPresence::Working.portrait_state(Work::new(Some(name), false), None),
                State::Focused
            );
        }
        for (activity, expected) in [
            ("reading", State::Reading),
            ("writing", State::Writing),
            ("running", State::Focused),
            ("talking", State::Collaborating),
            ("searching", State::Searching),
            ("future_activity", State::Focused),
        ] {
            let agent: AgentSummary = serde_json::from_value(serde_json::json!({
                "id": "peer", "name": "Peer", "mood": "focused", "activity": activity
            }))
            .unwrap();
            let motion = |p: BotPresence, tool, replying| {
                p.portrait_state(Work::new(tool, replying), Some(&agent))
            };
            assert_eq!(
                motion(BotPresence::of_peer(&agent, false), None, false),
                expected
            );
            assert_eq!(
                motion(BotPresence::Working, Some("  "), true),
                State::Writing
            );
            assert_eq!(
                motion(BotPresence::Working, Some("read"), true),
                State::Reading
            );
            assert_eq!(
                motion(BotPresence::Working, Some("bash"), true),
                State::Focused
            );
        }
        let legacy: AgentSummary = serde_json::from_value(serde_json::json!({
            "id": "peer", "name": "Peer", "mood": "researching"
        }))
        .unwrap();
        assert_eq!(
            BotPresence::Working.portrait_state(Work::default(), Some(&legacy)),
            State::Reading
        );
        let mut peer = legacy;
        peer.mood = AgentMood::Collaborating;
        let working = BotPresence::of_peer(&peer, false);
        assert_eq!(
            working.portrait_state(Work::default(), Some(&peer)),
            State::Collaborating
        );
        peer.activity = Some(AgentActivity::Writing);
        assert_eq!(
            working.portrait_state(Work::default(), Some(&peer)),
            State::Writing
        );
        assert_eq!(
            working.portrait_state(Work::new(Some("web_search"), true), Some(&peer)),
            State::Searching
        );
    }

    #[test]
    fn conversation_run_current_step_prefers_in_progress_then_pending() {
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
    fn presence_memory_prevents_working_from_reverting_to_thinking_mid_turn() {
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
        // After a completed hold expires, the next turn thinks again first.
        let after = t0 + DONE_HOLD + Duration::from_secs(1);
        assert_eq!(
            memory.settle("a", BotPresence::Idle, t0).0,
            BotPresence::Done
        );
        assert_eq!(
            memory.settle("a", BotPresence::Idle, after).0,
            BotPresence::Idle
        );
        assert_eq!(
            memory.settle("a", BotPresence::Thinking, after).0,
            BotPresence::Thinking
        );
    }

    #[test]
    fn chat_status_suppresses_blank_thinking_label_and_shows_step_or_replying() {
        for step in [None, Some("  ")] {
            assert_eq!(
                BotPresence::Thinking.chat_status(step, Work::default(), None),
                None
            );
        }
        assert_eq!(
            BotPresence::Thinking
                .chat_status(Some("Đang đọc tài liệu"), Work::default(), None)
                .as_deref(),
            Some("Đang đọc tài liệu")
        );
        assert_eq!(
            BotPresence::Working
                .chat_status(None, Work::new(None, true), None)
                .as_deref(),
            Some("Writing reply")
        );
    }

    #[test]
    fn status_line_with_work_prefers_explicit_step_then_falls_back_to_work() {
        let peer: AgentSummary = serde_json::from_value(serde_json::json!({
            "id": "peer", "name": "Peer", "mood": "focused", "activity": "searching"
        }))
        .unwrap();

        assert_eq!(
            BotPresence::Working.status_line_with_work(
                Some("  Đang kiểm tra cấu hình "),
                Work::new(Some("read"), true),
                Some(&peer),
            ),
            "Đang kiểm tra cấu hình"
        );
        assert_eq!(
            BotPresence::Working.status_line_with_work(
                None,
                Work::new(Some("web_search"), false),
                Some(&peer),
            ),
            "Searching the web"
        );
        assert_eq!(
            BotPresence::Working.status_line_with_work(
                None,
                Work::new(Some("update_status"), false),
                Some(&peer),
            ),
            "Searching"
        );
        assert_eq!(
            BotPresence::Working.status_line_with_work(None, Work::new(None, true), Some(&peer)),
            "Writing reply"
        );
        assert_eq!(
            BotPresence::Working.status_line_with_work(None, Work::default(), Some(&peer)),
            "Searching"
        );
        assert_eq!(
            BotPresence::Working.status_line_with_work(None, Work::default(), None),
            "Working"
        );
        assert_eq!(
            BotPresence::Thinking.status_line_with_work(
                Some("Chuẩn bị phân tích"),
                Work::default(),
                None,
            ),
            "Chuẩn bị phân tích"
        );
    }
}
