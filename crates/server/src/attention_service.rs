//! Operator attention inbox aggregation service.

use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use serde::Serialize;
use sqlx::Row;

use rushdino_agent::safety::{ItemKind, SpendBudgetStatus};
use rushdino_common::Result;

use crate::state::AppState;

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

    let pool = state.pool();
    // One blocker per Board follow-up awaiting restored access.
    for row in sqlx::query(
        "SELECT g.id, g.updated_at, c.id AS chat_id FROM heartbeat_goals g
         LEFT JOIN conversations c ON c.id=g.chat_id AND c.kind='user' AND c.owner_id='local'
           AND c.parent_id IS NULL AND c.archived_at IS NULL AND c.source IN ('desktop','session','desktop_peer')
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
            .to_owned(),
            agent_id: Some(rushdino_common::bot_identity::main_id(&pool).await?),
            conversation_id: chat,
            loop_id: None,
            request_id: None,
            timestamp: row.get("updated_at"),
        });
    }

    // Blocked or expired long-horizon goal routines.
    for row in sqlx::query(
        "SELECT l.id, l.agent_id, l.name, l.origin_chat_id, g.goal_status, g.blocker, g.updated_at
         FROM agent_loop_goals g
         JOIN agent_loops l ON l.id = g.loop_id
         WHERE g.goal_status IN ('blocked', 'expired')
         ORDER BY g.updated_at DESC LIMIT 50",
    )
    .fetch_all(pool.as_ref())
    .await?
    {
        let loop_id: String = row.get("id");
        let agent_id: String = row.get("agent_id");
        let name: String = row.get("name");
        let origin_chat: Option<String> = row.get("origin_chat_id");
        let goal_status: String = row.get("goal_status");
        let blocker: Option<String> = row.get("blocker");
        blockers += 1;
        let detail = match (goal_status.as_str(), blocker.as_deref()) {
            ("expired", _) => {
                "This goal reached its check limit or expiry without completing.".to_owned()
            }
            (_, Some(reason)) if !reason.trim().is_empty() => reason.to_owned(),
            _ => "This goal is blocked and needs your input before continuing.".to_owned(),
        };
        items.push(AttentionItem {
            id: format!("goal:{loop_id}"),
            kind: "blocker".into(),
            severity: "medium".into(),
            title: format!("Goal: {name}"),
            detail,
            agent_id: Some(agent_id),
            conversation_id: origin_chat,
            loop_id: Some(loop_id),
            request_id: None,
            timestamp: row.get("updated_at"),
        });
    }

    let board = board_questions(pool.clone(), None).await?;
    questions += board.len();
    items.extend(board.into_values());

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

/// One outstanding question per card. Prefer the explicit mention when a bot
/// also armed a wait. A recorded answer clears the wait before the next tick.
pub(crate) async fn board_questions(
    pool: Arc<sqlx::SqlitePool>,
    channel: Option<&str>,
) -> Result<HashMap<String, AttentionItem>> {
    let summaries = rushdino_agent::BotTaskStore::new(pool.clone())
        .comment_summaries()
        .await?;
    let rows = sqlx::query(
        "SELECT t.id, t.title, coalesce(w.owner,t.assigned_agent) AS owner, w.reason, coalesce(w.created_at,t.updated_at) AS created_at
         FROM bot_tasks t LEFT JOIN task_waits w ON w.task_id=t.id
           AND w.owner=t.assigned_agent AND t.status='needs_you'
           AND w.waiting_for='operator' AND w.state IN ('waiting','overdue') AND w.note_id IS NULL
         WHERE t.status='needs_you' AND (?1 IS NULL OR t.origin_channel_id=?1)",
    )
    .bind(channel)

    .fetch_all(pool.as_ref())
    .await?;
    let mut questions = HashMap::new();
    for row in rows {
        let task_id: String = row.get("id");
        let task_title: String = row.get("title");
        let (id, title, detail, agent, timestamp) = if let Some(note) = summaries
            .get(&task_id)
            .and_then(|s| s.latest_operator_mention.as_ref())
        {
            (
                format!("task-comment:{}", note.id),
                format!("{} mentioned you on \"{}\"", note.author, task_title),
                note.body.clone(),
                note.author.clone(),
                note.created_at.clone(),
            )
        } else {
            (
                format!("task-wait:{task_id}"),
                format!("Input needed on \"{task_title}\""),
                row.get::<Option<String>, _>("reason")
                    .unwrap_or_else(|| task_title.clone()),
                row.get::<Option<String>, _>("owner").unwrap_or_default(),
                row.get("created_at"),
            )
        };
        questions.insert(
            task_id,
            AttentionItem {
                id,
                kind: "question".to_owned(),
                severity: "high".to_owned(),
                title,
                detail,
                agent_id: Some(agent),
                conversation_id: None,
                loop_id: None,
                request_id: None,
                timestamp,
            },
        );
    }
    Ok(questions)
}
