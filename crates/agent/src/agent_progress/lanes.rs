use std::collections::{BTreeMap, HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use sqlx::Row;

use rushdino_common::{
    models::ToolCall,
    Result,
};

use crate::{
    agent_manager::AgentTemplate, conversation::ConversationManager, safety::AutoPause,
    system_broker::InputRequest,
};

use super::{
    live_status::derive_agent_statuses,
    types::{
        AgentMood, AgentProgressAgentIdentity, AgentProgressCard, AgentProgressCardStatus,
        AgentProgressColumns, AgentProgressEvent, AgentProgressLane, AgentProgressSummary,
        AgentProgressWindow,
    },
};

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
    let cutoff_str = cutoff.to_rfc3339();
    let pool = conversation.pool();
    // Only scan conversations updated within the lookback window that actually issued a
    // `message_agent` tool call, and project minimal columns instead of full transcripts.
    let active_conv_ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT c.id FROM conversations c \
         JOIN messages m ON m.conversation_id = c.id \
         WHERE c.owner_id = 'local' AND c.kind = 'user' AND c.updated_at >= ?1 \
           AND m.role = 'assistant' AND m.tool_calls LIKE '%message_agent%'",
    )
    .bind(&cutoff_str)
    .fetch_all(pool.as_ref())
    .await?;

    let mut events = Vec::new();
    if !active_conv_ids.is_empty() {
        for chunk in active_conv_ids.chunks(200) {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT conversation_id, id, role, tool_calls, created_at, \
                 CASE WHEN role = 'tool' AND content LIKE '[tool_error:%' THEN 1 ELSE 0 END AS is_error \
                 FROM messages WHERE conversation_id IN (",
            );
            let mut sep = qb.separated(",");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(") ORDER BY conversation_id ASC, created_at ASC, rowid ASC");
            let rows = qb.build().fetch_all(pool.as_ref()).await?;
            let mut pending_by_conv: HashMap<String, VecDeque<PendingToolCall>> = HashMap::new();
            for row in rows {
                let conv_id: String = row.try_get("conversation_id")?;
                let role: String = row.try_get("role")?;
                let created_at_raw: String = row.try_get("created_at")?;
                let Ok(created_at) = DateTime::parse_from_rfc3339(&created_at_raw)
                    .map(|dt| dt.with_timezone(&Utc))
                else {
                    continue;
                };
                match role.as_str() {
                    "assistant" => {
                        let raw_calls: Option<String> = row.try_get("tool_calls")?;
                        if let Some(tool_calls) = raw_calls
                            .as_deref()
                            .and_then(|json| serde_json::from_str::<Vec<ToolCall>>(json).ok())
                        {
                            let pending = pending_by_conv.entry(conv_id).or_default();
                            for call in tool_calls {
                                pending.push_back(PendingToolCall {
                                    call,
                                    started_at: created_at,
                                });
                            }
                        }
                    }
                    "tool" => {
                        let Some(call) = pending_by_conv
                            .get_mut(&conv_id)
                            .and_then(VecDeque::pop_front)
                        else {
                            continue;
                        };
                        if call.call.name != "message_agent" {
                            continue;
                        }
                        let msg_id: String = row.try_get("id")?;
                        let is_error: bool = row.try_get::<i64, _>("is_error")? != 0;
                        events.push(AgentProgressEvent {
                            id: format!("{conv_id}:{}:{msg_id}", call.call.id),
                            agent_id: target_agent_name(&call.call)
                                .unwrap_or_else(|| "unknown-agent".to_owned()),
                            title: agent_message_title(&call.call),
                            source_tool: call.call.name.clone(),
                            conversation_id: conv_id,
                            started_at: call.started_at,
                            completed_at: created_at,
                            is_error,
                        });
                    }
                    _ => {}
                }
            }
        }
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
        .map(|builder| {
            let build_cards =
                |mut events: Vec<AgentProgressEvent>, status: AgentProgressCardStatus| {
                    events.sort_by_key(|event| std::cmp::Reverse(event.completed_at));
                    events.truncate(per_column);
                    events
                        .into_iter()
                        .map(|event| event_to_card(event, status))
                        .collect::<Vec<_>>()
                };

            let now_cards = build_cards(builder.now, AgentProgressCardStatus::Now);
            let recent_cards = build_cards(builder.recent, AgentProgressCardStatus::Recent);
            let blocked_cards = build_cards(builder.blocked, AgentProgressCardStatus::Blocked);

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

fn event_to_card(
    event: AgentProgressEvent,
    status: AgentProgressCardStatus,
) -> AgentProgressCard {
    AgentProgressCard {
        id: event.id,
        status,
        title: event.title,
        source_tool: event.source_tool,
        conversation_id: event.conversation_id,
        started_at: event.started_at.to_rfc3339(),
        completed_at: event.completed_at.to_rfc3339(),
        is_error: event.is_error,
    }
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

pub fn humanize_agent_name(raw: &str) -> String {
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
