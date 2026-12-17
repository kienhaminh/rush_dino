//! Operator attention inbox aggregation service.

use chrono::{Duration, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::Row;

use rushdino_agent::safety::{ItemKind, SpendBudgetStatus};
use rushdino_common::Result;

use crate::state::AppState;

/// Bot messages that ask for the operator's attention, as an SQL list.
pub(crate) const ATTENTION_MESSAGE_KINDS_SQL: &str = "('blocker', 'question', 'review_request')";

/// Such a message needs the operator while pending, or for 24 hours after it was sent.
pub(crate) fn attention_message_cutoff(now: chrono::DateTime<Utc>) -> String {
    (now - Duration::hours(24)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionSummary {
    pub total: usize,
    pub questions: usize,
    pub paused: usize,
    pub blockers: usize,
    pub failed_routines: usize,
    pub budget_alerts: usize,
    pub pending_channels: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub timestamp: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionResponse {
    pub summary: AttentionSummary,
    pub budget: SpendBudgetStatus,
    pub items: Vec<AttentionItem>,
}

pub(crate) async fn collect_attention(state: &AppState) -> Result<AttentionResponse> {
    let mut items = Vec::new();
    let mut questions = 0usize;
    let mut paused = 0usize;
    let mut blockers = 0usize;
    let mut failed_routines = 0usize;
    let mut budget_alerts = 0usize;
    let mut pending_channels = 0usize;

    // 1. Pending question input requests.
    for req in state.input_gate.list_pending() {
        questions += 1;
        let detail = req
            .payload
            .spec
            .description
            .clone()
            .unwrap_or_else(|| "Waiting for operator input".to_owned());
        items.push(AttentionItem {
            id: format!("input:{}", req.request_id),
            kind: "question".to_owned(),
            severity: "high".to_owned(),
            title: req.payload.spec.title.clone(),
            detail,
            agent_id: None,
            conversation_id: Some(req.conversation_id.clone()),
            loop_id: None,
            request_id: Some(req.request_id),
            timestamp: req.created_at,
        });
    }

    // 2. Auto-paused bots waiting for operator resume.
    let health_map = state
        .runtime
        .safety()
        .auto_pause
        .health_map(ItemKind::Agent)
        .await?;
    for (agent_id, health) in health_map {
        if !health.paused() {
            continue;
        }
        paused += 1;
        let reason = match health.paused_reason.as_deref() {
            Some(rushdino_agent::safety::AUTO_PAUSED_BOUNDARY) => {
                "paused after the sandbox refused 3 of its requests in a row (see `rushdino security log`)".to_owned()
            }
            Some(reason) => reason.to_owned(),
            None => "auto-paused after repeated failures".to_owned(),
        };
        items.push(AttentionItem {
            id: format!("paused:{agent_id}"),
            kind: "paused_bot".to_owned(),
            severity: "high".to_owned(),
            title: format!("{agent_id} is paused"),
            detail: format!(
                "{reason} ({} consecutive failures)",
                health.consecutive_failures
            ),
            agent_id: Some(agent_id),
            conversation_id: None,
            loop_id: None,
            request_id: None,
            timestamp: health.paused_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
        });
    }

    // 3. Active blockers, questions, and review requests from bots.
    let pool = state.pool();
    let cutoff = attention_message_cutoff(Utc::now());
    let msg_rows = sqlx::query(&format!(
        "SELECT id, from_agent, to_agent, content, kind, state, created_at \
         FROM agent_messages \
         WHERE kind IN {ATTENTION_MESSAGE_KINDS_SQL} \
           AND (state = 'pending' OR created_at >= ?1) \
         ORDER BY created_at DESC LIMIT 20"
    ))
    .bind(&cutoff)
    .fetch_all(pool.as_ref())
    .await?;
    for row in msg_rows {
        blockers += 1;
        let id: String = row.get("id");
        let from_agent: String = row.get("from_agent");
        let to_agent: String = row.get("to_agent");
        let content: String = row.get("content");
        let kind: String = row.get("kind");
        let created_at: String = row.get("created_at");
        items.push(AttentionItem {
            id: format!("msg:{id}"),
            kind: kind.clone(),
            severity: if kind == "blocker" {
                "high".to_owned()
            } else {
                "medium".to_owned()
            },
            title: format!("{from_agent} → {to_agent} ({})", kind.replace('_', " ")),
            detail: content,
            agent_id: Some(from_agent),
            conversation_id: None,
            loop_id: None,
            request_id: None,
            timestamp: created_at,
        });
    }

    // One blocker per follow-up awaiting restored access.
    for row in sqlx::query(
        "SELECT g.id, g.updated_at, c.id AS chat_id FROM heartbeat_goals g
         LEFT JOIN conversations c ON c.id=g.chat_id AND c.kind='user' AND c.owner_id='local'
           AND c.parent_id IS NULL AND c.archived_at IS NULL AND c.source IN ('desktop','session')
         WHERE g.status='waiting_input' ORDER BY g.updated_at DESC LIMIT 50",
    )
    .fetch_all(pool.as_ref())
    .await?
    {
        let chat: Option<String> = row.get("chat_id");
        blockers += 1;
        items.push(AttentionItem {
            id: format!("follow-up:{}", row.get::<String, _>("id")),
            kind: "blocker".into(),
            severity: "medium".into(),
            title: "Board follow-up needs attention".into(),
            detail: if chat.is_none() {
                "The original chat is unavailable."
            } else {
                "The Board task is unavailable. Resume the check after restoring access."
            }
            .into(),
            agent_id: Some(rushdino_common::bot_identity::main_id(&pool).await?),
            conversation_id: chat,
            loop_id: None,
            request_id: None,
            timestamp: row.get("updated_at"),
        });
    }

    // Unanswered board comments mentioning the operator.
    let task_store = rushdino_agent::BotTaskStore::new(pool.clone());
    let summaries = task_store.comment_summaries().await?;
    for (task_id, summary) in summaries {
        if !summary.needs_operator_reply {
            continue;
        }
        let Some(note) = summary.latest_operator_mention else {
            continue;
        };
        let Some(task) = task_store.get(&task_id).await? else {
            continue;
        };
        if task.status == rushdino_agent::BotTaskStatus::Done {
            continue;
        }
        questions += 1;
        items.push(AttentionItem {
            id: format!("task-comment:{}", note.id),
            kind: "question".to_owned(),
            severity: "high".to_owned(),
            title: format!("{} mentioned you on \"{}\"", note.author, task.title),
            detail: note.body,
            agent_id: Some(note.author),
            conversation_id: None,
            loop_id: None,
            request_id: None,
            timestamp: note.created_at,
        });
    }

    // Recent failed recurring routines (latest run per loop when currently failed).
    let loop_rows = sqlx::query(
        "SELECT id, agent_id, name, last_status, last_error, last_run_at, updated_at \
         FROM agent_loops \
         WHERE last_status IN ('failed', 'skipped_budget') \
         ORDER BY updated_at DESC LIMIT 20",
    )
    .fetch_all(pool.as_ref())
    .await?;
    for row in loop_rows {
        failed_routines += 1;
        let loop_id: String = row.get("id");
        let agent_id: String = row.get("agent_id");
        let name: String = row.get("name");
        let last_status: Option<String> = row.get("last_status");
        let last_error: Option<String> = row.get("last_error");
        let last_run_at: Option<String> = row.get("last_run_at");
        let updated_at: String = row.get("updated_at");
        let is_budget = last_status.as_deref() == Some("skipped_budget");
        items.push(AttentionItem {
            id: format!("loop:{loop_id}"),
            kind: if is_budget {
                "budget_skipped_routine".to_owned()
            } else {
                "failed_routine".to_owned()
            },
            severity: "medium".to_owned(),
            title: format!("Routine `{name}` ({agent_id})"),
            detail: last_error
                .unwrap_or_else(|| last_status.unwrap_or_else(|| "routine run failed".to_owned())),
            agent_id: Some(agent_id),
            conversation_id: None,
            loop_id: Some(loop_id),
            request_id: None,
            timestamp: last_run_at.unwrap_or(updated_at),
        });
    }

    // 5. Outside chats waiting for review (docs/features/channels.md#channels).
    let pending = sqlx::query(
        "SELECT id, platform, kind, title, created_at FROM current_channels WHERE state = 'pending' \
         ORDER BY created_at DESC LIMIT 50",
    )
    .fetch_all(pool.as_ref())
    .await?;
    for row in pending {
        pending_channels += 1;
        let id: String = row.get("id");
        let title: String = row.get("title");
        let kind: String = row.get("kind");
        let platform: String = row.get("platform");
        items.push(AttentionItem {
            id: format!("channel:{id}"),
            kind: "pending_channel".to_owned(),
            severity: "medium".to_owned(),
            title: if title.trim().is_empty() {
                "A new outside chat is waiting".to_owned()
            } else {
                format!("New chat: {title}")
            },
            detail: format!(
                "A {platform} {kind} reached a bot. Nobody answers there until you review it in Channels."
            ),
            agent_id: None,
            conversation_id: None,
            loop_id: None,
            request_id: None,
            timestamp: row.get("created_at"),
        });
    }

    // 6. Spend budget alerts (>= 80% warning or >= 100% exceeded).
    let budget = state.runtime.safety().budget_status().await?;
    if budget.warning {
        budget_alerts += 1;
        let detail = if budget.exceeded {
            if budget.allow_over_budget {
                "Spend limit reached (over-budget override enabled)".to_owned()
            } else {
                "Spend limit reached — new turns and routines are paused until limit increases or override is enabled".to_owned()
            }
        } else {
            "Spend has crossed 80% of the configured budget".to_owned()
        };
        items.push(AttentionItem {
            id: "budget:spend".to_owned(),
            kind: "budget_alert".to_owned(),
            severity: if budget.exceeded {
                "high".to_owned()
            } else {
                "medium".to_owned()
            },
            title: if budget.exceeded {
                "Spend budget reached".to_owned()
            } else {
                "Spend approaching budget".to_owned()
            },
            detail,
            agent_id: None,
            conversation_id: None,
            loop_id: None,
            request_id: None,
            timestamp: Utc::now().to_rfc3339(),
        });
    }

    items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));

    let summary = AttentionSummary {
        total: items.len(),
        questions,
        paused,
        blockers,
        failed_routines,
        budget_alerts,
        pending_channels,
    };

    Ok(AttentionResponse {
        summary,
        budget,
        items,
    })
}
