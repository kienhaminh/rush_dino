use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::{
    models::{Conversation, Message, Role, ToolCall},
    Result,
};

use crate::{
    agent_manager::AgentTemplate,
    agent_message_store::AgentMessageState,
    conversation::ConversationManager,
    runtime::RunState,
    safety::{AutoPause, ItemHealth, ItemKind},
    system_broker::InputRequest,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentMood {
    #[default]
    Idle,
    Focused,
    Researching,
    Collaborating,
    WaitingApproval,
    Blocked,
}

impl AgentMood {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Focused => "focused",
            Self::Researching => "researching",
            Self::Collaborating => "collaborating",
            Self::WaitingApproval => "waiting_approval",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLiveStatus {
    pub mood: AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    pub pending_inbox_count: usize,
    pub pending_approval_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_completed_at: Option<String>,
    pub health: ItemHealth,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveRunSignal {
    pub id: String,
    pub state: RunState,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub source: Option<String>,
    pub title: String,
    pub active_tool: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveMessageSignal {
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    pub state: AgentMessageState,
    pub kind: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentProgressCardStatus {
    Now,
    Recent,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressCard {
    pub id: String,
    pub status: AgentProgressCardStatus,
    pub title: String,
    pub source_tool: String,
    pub conversation_id: String,
    pub started_at: String,
    pub completed_at: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressColumns {
    pub now: Vec<AgentProgressCard>,
    pub recent: Vec<AgentProgressCard>,
    pub blocked: Vec<AgentProgressCard>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressSummary {
    pub now_count: usize,
    pub recent_count: usize,
    pub blocked_count: usize,
    pub total_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressLane {
    pub agent_id: String,
    pub name: String,
    pub emoji: String,
    pub mood: AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    pub pending_inbox_count: usize,
    pub summary: AgentProgressSummary,
    pub columns: AgentProgressColumns,
}

#[derive(Debug, Clone)]
pub struct AgentProgressAgentIdentity {
    pub id: String,
    pub name: String,
    pub emoji: String,
}

#[derive(Debug, Clone)]
pub struct AgentProgressEvent {
    pub id: String,
    pub agent_id: String,
    pub title: String,
    pub source_tool: String,
    pub conversation_id: String,
    pub started_at: DateTime<Utc>,
    pub completed_at: DateTime<Utc>,
    pub is_error: bool,
}

#[derive(Debug, Clone)]
struct AgentProgressLaneBuilder {
    identity: AgentProgressAgentIdentity,
    now: Vec<AgentProgressEvent>,
    recent: Vec<AgentProgressEvent>,
    blocked: Vec<AgentProgressEvent>,
}

impl AgentProgressLaneBuilder {
    fn from_identity(identity: AgentProgressAgentIdentity) -> Self {
        Self {
            identity,
            now: Vec::new(),
            recent: Vec::new(),
            blocked: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct PendingToolCall {
    call: ToolCall,
    started_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
pub struct AgentProgressWindow {
    pub lookback_minutes: u32,
    pub per_column: usize,
    pub active_window_seconds: u32,
    pub now: DateTime<Utc>,
}

pub async fn build_lanes_from_conversation_store(
    conversation: &ConversationManager,
    auto_pause: &AutoPause,
    pending_input_requests: &[InputRequest],
    templates: Vec<AgentTemplate>,
    window: AgentProgressWindow,
) -> Result<Vec<AgentProgressLane>> {
    let AgentProgressWindow {
        lookback_minutes,
        per_column,
        active_window_seconds,
        now,
    } = window;
    let cutoff = now - Duration::minutes(i64::from(lookback_minutes.max(1)));
    let conversations = conversation.list_conversations().await?;
    let mut events = Vec::new();

    for record in conversations
        .into_iter()
        .filter(|item| item.updated_at >= cutoff)
    {
        let messages = conversation.get_messages(&record.id).await?;
        events.extend(extract_agent_message_events(&record, &messages));
    }

    let mut identities = templates
        .into_iter()
        .map(agent_identity_from_template)
        .collect::<Vec<_>>();
    identities.sort_by(|a, b| a.name.cmp(&b.name));

    let mut lanes =
        build_lanes_from_events(identities, events, per_column, active_window_seconds, now);
    let agent_ids: Vec<String> = lanes.iter().map(|lane| lane.agent_id.clone()).collect();
    let mut statuses = derive_agent_statuses(
        conversation.pool().as_ref(),
        auto_pause,
        pending_input_requests,
        &agent_ids,
    )
    .await?;
    for lane in &mut lanes {
        if let Some(status) = statuses.remove(&lane.agent_id) {
            lane.mood = status.mood;
            lane.active_task = status.active_task;
            lane.pending_inbox_count = status.pending_inbox_count;
        }
    }
    Ok(lanes)
}

/// Derives live working mood, active task, pending inbox count, and auto-pause health
/// for each requested agent id.
pub async fn derive_agent_statuses(
    pool: &SqlitePool,
    auto_pause: &AutoPause,
    pending_input_requests: &[InputRequest],
    agent_ids: &[String],
) -> Result<HashMap<String, AgentLiveStatus>> {
    if agent_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let health_map = auto_pause.health_map(ItemKind::Agent).await?;

    let run_rows = sqlx::query(
        "SELECT id, state, session_id, conversation_id, source, title, active_tool \
         FROM runtime_runs \
         WHERE state NOT IN ('completed', 'failed', 'aborted') \
         ORDER BY updated_at DESC",
    )
    .fetch_all(pool)
    .await?;
    let mut runs = Vec::with_capacity(run_rows.len());
    for row in run_rows {
        let state_raw: String = row.try_get("state")?;
        let Ok(state) = RunState::parse(&state_raw) else {
            continue;
        };
        runs.push(ActiveRunSignal {
            id: row.try_get("id")?,
            state,
            session_id: row.try_get("session_id")?,
            conversation_id: row.try_get("conversation_id")?,
            source: row.try_get("source")?,
            title: row.try_get("title")?,
            active_tool: row.try_get("active_tool")?,
        });
    }

    let msg_rows = sqlx::query(
        "SELECT from_agent, to_agent, content, state, kind \
         FROM agent_messages \
         WHERE state IN ('pending', 'processing') \
         ORDER BY created_at DESC",
    )
    .fetch_all(pool)
    .await?;
    let mut messages = Vec::with_capacity(msg_rows.len());
    for row in msg_rows {
        let state_raw: String = row.try_get("state")?;
        let state = match state_raw.as_str() {
            "pending" => AgentMessageState::Pending,
            "processing" => AgentMessageState::Processing,
            _ => continue,
        };
        messages.push(ActiveMessageSignal {
            from_agent: row.try_get("from_agent")?,
            to_agent: row.try_get("to_agent")?,
            content: row.try_get("content")?,
            state,
            kind: row.try_get("kind")?,
        });
    }

    let mut last_completed_map = HashMap::<String, String>::new();
    let completed_run_rows = sqlx::query(
        "SELECT conversation_id, session_id, source, COALESCE(completed_at, updated_at) AS done_at \
         FROM runtime_runs \
         WHERE state = 'completed' \
         ORDER BY done_at DESC LIMIT 200",
    )
    .fetch_all(pool)
    .await?;
    for row in completed_run_rows {
        let conv: Option<String> = row.try_get("conversation_id")?;
        let sess: Option<String> = row.try_get("session_id")?;
        let src: Option<String> = row.try_get("source")?;
        let done_at: String = row.try_get("done_at")?;
        for agent_id in agent_ids {
            if last_completed_map.contains_key(agent_id) {
                continue;
            }
            if run_matches_agent(conv.as_deref(), sess.as_deref(), src.as_deref(), agent_id) {
                last_completed_map.insert(agent_id.clone(), done_at.clone());
            }
        }
    }
    let processed_msg_rows = sqlx::query(
        "SELECT from_agent, to_agent, created_at FROM agent_messages \
         WHERE state = 'processed' \
         ORDER BY created_at DESC LIMIT 200",
    )
    .fetch_all(pool)
    .await?;
    for row in processed_msg_rows {
        let from_agent: String = row.try_get("from_agent")?;
        let to_agent: String = row.try_get("to_agent")?;
        let created_at: String = row.try_get("created_at")?;
        for agent_id in [&from_agent, &to_agent] {
            if agent_id != "operator" && agent_id != "user" && agent_id != "loop" {
                last_completed_map
                    .entry(agent_id.clone())
                    .and_modify(|existing| {
                        if created_at > *existing {
                            *existing = created_at.clone();
                        }
                    })
                    .or_insert_with(|| created_at.clone());
            }
        }
    }

    let mut statuses = HashMap::with_capacity(agent_ids.len());
    for agent_id in agent_ids {
        let health = health_map.get(agent_id).cloned().unwrap_or_default();
        let mut status =
            derive_agent_live_status(agent_id, health, &runs, &messages, pending_input_requests);
        status.last_completed_at = last_completed_map.remove(agent_id);
        statuses.insert(agent_id.clone(), status);
    }
    Ok(statuses)
}

pub(crate) fn derive_agent_live_status(
    agent_id: &str,
    health: ItemHealth,
    runs: &[ActiveRunSignal],
    messages: &[ActiveMessageSignal],
    pending_input_requests: &[InputRequest],
) -> AgentLiveStatus {
    let pending_inbox_count = messages
        .iter()
        .filter(|msg| msg.to_agent == agent_id && msg.state == AgentMessageState::Pending)
        .count();

    let agent_runs: Vec<&ActiveRunSignal> = runs
        .iter()
        .filter(|run| {
            run_matches_agent(
                run.conversation_id.as_deref(),
                run.session_id.as_deref(),
                run.source.as_deref(),
                agent_id,
            )
        })
        .collect();
    let run_ids: HashSet<&str> = agent_runs.iter().map(|run| run.id.as_str()).collect();
    let matching_inputs: Vec<&InputRequest> = pending_input_requests
        .iter()
        .filter(|req| input_request_matches_agent(req, agent_id, &run_ids))
        .collect();
    let pending_approval_count = matching_inputs.len();

    // 1. Blocked: auto-paused or explicit blocked run.
    if health.paused() {
        return AgentLiveStatus {
            mood: AgentMood::Blocked,
            active_task: health
                .paused_reason
                .clone()
                .map(|reason| summarize_task(&reason)),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }
    if let Some(blocked_run) = agent_runs.iter().find(|run| run.state == RunState::Blocked) {
        return AgentLiveStatus {
            mood: AgentMood::Blocked,
            active_task: non_empty_task(&blocked_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }

    // 2. WaitingApproval: pending input/approval requests or run awaiting input/approval.
    if let Some(req) = matching_inputs.first() {
        return AgentLiveStatus {
            mood: AgentMood::WaitingApproval,
            active_task: non_empty_task(&req.payload.spec.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }
    if let Some(awaiting_run) = agent_runs.iter().find(|run| {
        matches!(
            run.state,
            RunState::AwaitingApproval | RunState::AwaitingInput
        )
    }) {
        return AgentLiveStatus {
            mood: AgentMood::WaitingApproval,
            active_task: non_empty_task(&awaiting_run.title),
            pending_inbox_count,
            pending_approval_count: pending_approval_count.max(1),
            last_completed_at: None,
            health,
        };
    }

    // 3. Researching: active run currently using a research/inspection tool.
    if let Some(research_run) = agent_runs.iter().find(|run| {
        run.state == RunState::Running && run.active_tool.as_deref().is_some_and(is_research_tool)
    }) {
        return AgentLiveStatus {
            mood: AgentMood::Researching,
            active_task: non_empty_task(&research_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }

    // 4. Collaborating: active run calling message_agent or active peer message exchange.
    if let Some(collab_run) = agent_runs.iter().find(|run| {
        run.state == RunState::Running
            && run
                .active_tool
                .as_deref()
                .is_some_and(is_collaboration_tool)
    }) {
        return AgentLiveStatus {
            mood: AgentMood::Collaborating,
            active_task: non_empty_task(&collab_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }
    if let Some(collab_msg) = messages
        .iter()
        .find(|msg| is_collaborating_message(agent_id, msg))
    {
        return AgentLiveStatus {
            mood: AgentMood::Collaborating,
            active_task: non_empty_task(&collab_msg.content),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }

    // 5. Focused: active running/queued run or processing inbox task.
    if let Some(active_run) = agent_runs
        .iter()
        .find(|run| matches!(run.state, RunState::Running | RunState::Queued))
    {
        return AgentLiveStatus {
            mood: AgentMood::Focused,
            active_task: non_empty_task(&active_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }
    if let Some(processing_msg) = messages
        .iter()
        .find(|msg| msg.to_agent == agent_id && msg.state == AgentMessageState::Processing)
    {
        return AgentLiveStatus {
            mood: AgentMood::Focused,
            active_task: non_empty_task(&processing_msg.content),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
        };
    }

    // 6. Idle.
    AgentLiveStatus {
        mood: AgentMood::Idle,
        active_task: None,
        pending_inbox_count,
        pending_approval_count,
        last_completed_at: None,
        health,
    }
}

fn is_research_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "web_search" | "web_fetch" | "read" | "glob" | "grep" | "skill_search" | "skill_load"
    )
}

fn is_collaboration_tool(tool_name: &str) -> bool {
    matches!(tool_name, "message_agent" | "agent_inbox")
}

fn is_collaborating_message(agent_id: &str, msg: &ActiveMessageSignal) -> bool {
    if msg.to_agent == agent_id && msg.state == AgentMessageState::Processing {
        return matches!(msg.kind.as_str(), "handoff" | "question" | "review_request")
            || !matches!(msg.from_agent.as_str(), "operator" | "main" | "loop");
    }
    msg.from_agent == agent_id
        && matches!(
            msg.state,
            AgentMessageState::Pending | AgentMessageState::Processing
        )
        && msg.to_agent != "operator"
}

fn matches_agent_key(value: &str, agent_id: &str) -> bool {
    value == agent_id
        || value == format!("inbox-{agent_id}")
        || value.starts_with(&format!("inbox-{agent_id}@"))
        || value == format!("agent:{agent_id}")
}

fn run_matches_agent(
    conversation_id: Option<&str>,
    session_id: Option<&str>,
    source: Option<&str>,
    agent_id: &str,
) -> bool {
    if agent_id == crate::agent_manager::MAIN_BOT_ID {
        let is_main_conv = conversation_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID || matches_agent_key(val, agent_id)
        });
        let is_main_src = source.is_some_and(|val| {
            matches!(val, "desktop" | "session" | "main") || matches_agent_key(val, agent_id)
        });
        let is_main_sess = session_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID || matches_agent_key(val, agent_id)
        });
        return is_main_conv || is_main_src || is_main_sess;
    }
    conversation_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || session_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || source.is_some_and(|val| matches_agent_key(val, agent_id))
}

fn input_request_matches_agent(
    req: &InputRequest,
    agent_id: &str,
    agent_run_ids: &HashSet<&str>,
) -> bool {
    let humanized = humanize_agent_name(agent_id);
    if matches_agent_key(&req.conversation_id, agent_id)
        || matches_agent_key(&req.session_id, agent_id)
        || req
            .run_id
            .as_deref()
            .is_some_and(|run_id| agent_run_ids.contains(run_id))
        || req.payload.spec.title == format!("{humanized} needs your approval")
        || req.payload.spec.title == format!("{humanized} wants to run a risky command")
    {
        return true;
    }
    if agent_id == crate::agent_manager::MAIN_BOT_ID {
        let is_peer_title = (req.payload.spec.title.ends_with(" needs your approval")
            || req.payload.spec.title.ends_with(" wants to run a risky command"))
            && !req.payload.spec.title.starts_with(&format!("{humanized} "));
        let on_desktop = req.conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
            || req.session_id == rushdino_common::models::DESKTOP_CONVERSATION_ID;
        return on_desktop && !is_peer_title;
    }
    false
}

fn non_empty_task(raw: &str) -> Option<String> {
    let summarized = summarize_task(raw);
    (!summarized.is_empty()).then_some(summarized)
}

fn summarize_task(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short = collapsed.chars().take(120).collect::<String>();
    if collapsed.chars().count() > 120 {
        short.push_str("...");
    }
    short
}

pub fn build_lanes_from_events(
    identities: Vec<AgentProgressAgentIdentity>,
    events: Vec<AgentProgressEvent>,
    per_column: usize,
    active_window_seconds: u32,
    now: DateTime<Utc>,
) -> Vec<AgentProgressLane> {
    let mut lane_map = BTreeMap::<String, AgentProgressLaneBuilder>::new();
    let mut per_column = per_column;
    if per_column == 0 {
        per_column = 1;
    }

    for identity in identities {
        lane_map.insert(
            identity.id.clone(),
            AgentProgressLaneBuilder::from_identity(identity),
        );
    }

    for event in events {
        let status = classify_event(&event, active_window_seconds, now);
        let builder =
            lane_map
                .entry(event.agent_id.clone())
                .or_insert_with(|| AgentProgressLaneBuilder {
                    identity: AgentProgressAgentIdentity {
                        id: event.agent_id.clone(),
                        name: humanize_agent_name(&event.agent_id),
                        emoji: "❔".to_owned(),
                    },
                    now: Vec::new(),
                    recent: Vec::new(),
                    blocked: Vec::new(),
                });

        match status {
            AgentProgressCardStatus::Now => builder.now.push(event),
            AgentProgressCardStatus::Recent => builder.recent.push(event),
            AgentProgressCardStatus::Blocked => builder.blocked.push(event),
        }
    }

    lane_map
        .into_values()
        .map(|mut builder| {
            builder
                .now
                .sort_by_key(|event| std::cmp::Reverse(event.completed_at));
            builder
                .recent
                .sort_by_key(|event| std::cmp::Reverse(event.completed_at));
            builder
                .blocked
                .sort_by_key(|event| std::cmp::Reverse(event.completed_at));

            builder.now.truncate(per_column);
            builder.recent.truncate(per_column);
            builder.blocked.truncate(per_column);

            let now_cards = builder
                .now
                .into_iter()
                .map(event_to_card_now)
                .collect::<Vec<_>>();
            let recent_cards = builder
                .recent
                .into_iter()
                .map(event_to_card_recent)
                .collect::<Vec<_>>();
            let blocked_cards = builder
                .blocked
                .into_iter()
                .map(event_to_card_blocked)
                .collect::<Vec<_>>();

            let last_activity_at = now_cards
                .iter()
                .chain(recent_cards.iter())
                .chain(blocked_cards.iter())
                .map(|card| card.completed_at.as_str())
                .max()
                .map(|value| value.to_owned());

            let summary = AgentProgressSummary {
                now_count: now_cards.len(),
                recent_count: recent_cards.len(),
                blocked_count: blocked_cards.len(),
                total_count: now_cards.len() + recent_cards.len() + blocked_cards.len(),
                last_activity_at,
            };

            AgentProgressLane {
                agent_id: builder.identity.id,
                name: builder.identity.name,
                emoji: builder.identity.emoji,
                mood: AgentMood::Idle,
                active_task: None,
                pending_inbox_count: 0,
                summary,
                columns: AgentProgressColumns {
                    now: now_cards,
                    recent: recent_cards,
                    blocked: blocked_cards,
                },
            }
        })
        .collect()
}

fn classify_event(
    event: &AgentProgressEvent,
    active_window_seconds: u32,
    now: DateTime<Utc>,
) -> AgentProgressCardStatus {
    if event.is_error {
        return AgentProgressCardStatus::Blocked;
    }
    let elapsed = now.signed_duration_since(event.completed_at).num_seconds();
    if elapsed <= i64::from(active_window_seconds.max(1)) {
        AgentProgressCardStatus::Now
    } else {
        AgentProgressCardStatus::Recent
    }
}

fn event_to_card_now(event: AgentProgressEvent) -> AgentProgressCard {
    AgentProgressCard {
        id: event.id,
        status: AgentProgressCardStatus::Now,
        title: event.title,
        source_tool: event.source_tool,
        conversation_id: event.conversation_id,
        started_at: event.started_at.to_rfc3339(),
        completed_at: event.completed_at.to_rfc3339(),
        is_error: event.is_error,
    }
}

fn event_to_card_recent(event: AgentProgressEvent) -> AgentProgressCard {
    AgentProgressCard {
        id: event.id,
        status: AgentProgressCardStatus::Recent,
        title: event.title,
        source_tool: event.source_tool,
        conversation_id: event.conversation_id,
        started_at: event.started_at.to_rfc3339(),
        completed_at: event.completed_at.to_rfc3339(),
        is_error: event.is_error,
    }
}

fn event_to_card_blocked(event: AgentProgressEvent) -> AgentProgressCard {
    AgentProgressCard {
        id: event.id,
        status: AgentProgressCardStatus::Blocked,
        title: event.title,
        source_tool: event.source_tool,
        conversation_id: event.conversation_id,
        started_at: event.started_at.to_rfc3339(),
        completed_at: event.completed_at.to_rfc3339(),
        is_error: event.is_error,
    }
}

fn extract_agent_message_events(
    conversation: &Conversation,
    messages: &[Message],
) -> Vec<AgentProgressEvent> {
    let mut pending = VecDeque::<PendingToolCall>::new();
    let mut events = Vec::new();

    for message in messages {
        match message.role {
            Role::Assistant => {
                if let Some(tool_calls) = &message.tool_calls {
                    for call in tool_calls {
                        pending.push_back(PendingToolCall {
                            call: call.clone(),
                            started_at: message.created_at,
                        });
                    }
                }
            }
            Role::Tool => {
                let Some(call) = pending.pop_front() else {
                    continue;
                };
                if call.call.name != "message_agent" {
                    continue;
                }
                events.push(AgentProgressEvent {
                    id: format!("{}:{}:{}", conversation.id, call.call.id, message.id),
                    agent_id: target_agent_name(&call.call)
                        .unwrap_or_else(|| "unknown-agent".to_owned()),
                    title: agent_message_title(&call.call),
                    source_tool: call.call.name.clone(),
                    conversation_id: conversation.id.clone(),
                    started_at: call.started_at,
                    completed_at: message.created_at,
                    is_error: message.content.starts_with("[tool_error:"),
                });
            }
            _ => {}
        }
    }

    events
}

fn target_agent_name(call: &ToolCall) -> Option<String> {
    call.arguments
        .get("to")
        .or_else(|| call.arguments.get("agent_name"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn agent_message_title(call: &ToolCall) -> String {
    let task = call
        .arguments
        .get("content")
        .or_else(|| call.arguments.get("message"))
        .or_else(|| call.arguments.get("task"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Agent message");
    let mut short = task.chars().take(160).collect::<String>();
    if task.chars().count() > 160 {
        short.push_str("...");
    }
    short
}

fn agent_identity_from_template(template: AgentTemplate) -> AgentProgressAgentIdentity {
    AgentProgressAgentIdentity {
        id: template.name.clone(),
        name: humanize_agent_name(&template.name),
        emoji: template.icon.unwrap_or_else(|| "🤖".to_owned()),
    }
}

pub(crate) fn humanize_agent_name(raw: &str) -> String {
    raw.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = first.to_uppercase().to_string();
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "agent_progress_tests.rs"]
mod tests;
