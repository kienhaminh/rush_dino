//! Board task validation, decoration, dispatch, comments, and team activity feed.

use std::collections::HashMap;

use serde_json::{json, Value};
use sqlx::Row;

use rushdino_agent::{
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
    team_ops::{normalize_agent_name, AssignWorkInput},
    AgentMessage, BotTaskStore, TaskCommentSummary, UpdateBotTaskInput,
};
use rushdino_common::{AppError, Result};

use super::{bots::optional_bot_filter, offline_agent_manager};
use crate::state::AppState;

pub(crate) async fn validate_assigned_agent(state: &AppState, raw: &str) -> Result<String> {
    let agent = normalize_agent_name(raw);
    rushdino_common::bot_identity::resolve(&state.pool(), &agent)
        .await
        .map_err(|e| match e {
            AppError::NotFound(_) => AppError::Validation(format!("unknown agent: {agent}")),
            error => error,
        })
}

pub(crate) async fn decorate_board_tasks(
    pool: &sqlx::SqlitePool,
    store: &BotTaskStore,
    items: &mut [Value],
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    rushdino_agent::task_waits::decorate(pool, items).await?;
    decorate_origins(pool, items).await?;
    decorate_evidence(pool, items).await?;
    let summaries = match items {
        [card] => store.comment_summaries_for(card["id"].as_str()).await?,
        _ => store.comment_summaries().await?,
    };
    decorate_comment_summaries(items, &summaries);
    Ok(())
}

/// Resolve names only for operator responses. json_each retains each card's array
/// index, so filtered lists need neither a second lookup nor a fixed bind limit.
async fn decorate_origins(pool: &sqlx::SqlitePool, items: &mut [Value]) -> Result<()> {
    // Use the response's normalized labels, even if a concurrent edit changes them.
    let cards: Vec<_> = items
        .iter()
        .map(|item| (&item["id"], &item["labels"]))
        .collect();
    let rows = sqlx::query(
        "SELECT card.key AS idx, CASE g.kind WHEN 'group' THEN g.id END AS originGroupId,
                CASE g.kind WHEN 'group' THEN g.title END AS groupName,
                s.id AS spaceId, s.name AS spaceName
         FROM json_each(?) card
         JOIN bot_tasks t ON t.id = json_extract(card.value, '$[0]')
         LEFT JOIN group_chats g ON g.id = t.origin_group_id
         LEFT JOIN spaces s ON s.id = COALESCE((
             SELECT f.space_id
             FROM json_each(card.value, '$[1]') label
             JOIN space_files f ON f.id = substr(label.value, length('space-file:') + 1)
             WHERE label.value GLOB 'space-file:*'
             ORDER BY label.key LIMIT 1
         ), g.space_id)
         WHERE g.id IS NOT NULL OR s.id IS NOT NULL",
    )
    .bind(json!(cards).to_string())
    .fetch_all(pool)
    .await?;
    for row in rows {
        let item = &mut items[row.try_get::<i64, _>("idx")? as usize];
        for field in ["originGroupId", "groupName", "spaceId", "spaceName"] {
            if let Some(value) = row.try_get::<Option<String>, _>(field)? {
                item[field] = Value::String(value);
            }
        }
    }
    Ok(())
}

fn decorate_comment_summaries(
    items: &mut [Value],
    summaries: &HashMap<String, TaskCommentSummary>,
) {
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let summary = summaries.get(id);
        obj.insert(
            "commentCount".to_owned(),
            json!(summary.map_or(0, |s| s.comment_count)),
        );
        obj.insert(
            "needsOperatorReply".to_owned(),
            json!(summary.is_some_and(|s| s.needs_operator_reply)),
        );
    }
}

async fn decorate_evidence(pool: &sqlx::SqlitePool, cards: &mut [Value]) -> Result<()> {
    let ids: Vec<_> = cards.iter().map(|v| &v["id"]).collect();
    let rows = sqlx::query(
        "SELECT k.key AS idx, e.summary, e.urls_json, e.merged_json, c.confirmed_by, c.confirmed_at
         FROM json_each(?) k
         LEFT JOIN task_evidence e ON e.task_id = k.value
         LEFT JOIN bot_task_confirmations c ON c.task_id = k.value
         WHERE e.task_id IS NOT NULL OR c.confirmed_by IS NOT NULL",
    )
    .bind(json!(ids).to_string())
    .fetch_all(pool)
    .await?;
    for row in rows {
        let card = &mut cards[row.try_get::<i64, _>("idx")? as usize];
        for (field, col) in [
            ("summary", "summary"),
            ("confirmedBy", "confirmed_by"),
            ("confirmedAt", "confirmed_at"),
        ] {
            if let Some(val) = row.try_get::<Option<String>, _>(col)? {
                card[field] = json!(val);
            }
        }
        for (field, col) in [("evidence", "urls_json"), ("mergedPrs", "merged_json")] {
            if let Some(raw) = row.try_get::<Option<String>, _>(col)? {
                card[field] =
                    serde_json::from_str(&raw).map_err(|e| AppError::Agent(e.to_string()))?;
            }
        }
    }
    Ok(())
}

pub(crate) async fn dispatch_board_task(
    state: &AppState,
    task_id: &str,
    requested_agent_id: Option<&str>,
) -> Result<Value> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(task_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let target_agent = requested_agent_id
        .map(normalize_agent_name)
        .filter(|s| !s.is_empty())
        .or_else(|| task.assigned_agent.clone())
        .ok_or_else(|| AppError::Validation("choose an assigned bot before dispatching".into()))?;

    let target_agent = rushdino_common::bot_identity::resolve(&state.pool(), &target_agent).await?;
    let prompt = rushdino_agent::team_board::task_brief(&task);
    rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool())
        .reset_autopull_streak(&target_agent)
        .await?;

    let message_id = if let Some(engine) = state.engine_opt() {
        let record = engine
            .dispatch_board_task(
                &task.id,
                AssignWorkInput {
                    agent_id: target_agent.clone(),
                    message: prompt,
                },
            )
            .await?;
        record.assignment_id
    } else {
        let manager = offline_agent_manager(&state.runtime).await?;
        let teammate = manager
            .get(&target_agent)
            .ok_or_else(|| AppError::Validation(format!("unknown agent: {target_agent}")))?;
        let messages = AgentMessageStore::new(state.pool());
        let delivered = messages
            .send_board_task(
                &task.id,
                SendMessageOptions {
                    from: rushdino_agent::team_board::BOARD_SENDER.to_owned(),
                    to: target_agent.clone(),
                    content: prompt,
                    state: if teammate.inbox_enabled {
                        AgentMessageState::Pending
                    } else {
                        AgentMessageState::Processed
                    },
                    kind: Some("assignment".to_owned()),
                    ..Default::default()
                },
            )
            .await?;
        delivered.id
    };

    let updated = store
        .get(&task.id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let overlaps = rushdino_agent::team_board::flag_overlaps(
        state.pool(),
        &AgentMessageStore::new(state.pool()),
        &updated,
    )
    .await
    .unwrap_or_default();
    Ok(json!({
        "task": updated,
        "messageId": message_id,
        "possibleOverlaps": overlaps,
    }))
}

pub(crate) async fn post_board_comment(
    state: &AppState,
    task_id: &str,
    body: &str,
    reply_to_note_id: Option<&str>,
) -> Result<rushdino_agent::BotTaskNote> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(task_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let reply_to = reply_to_note_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let parent_author = match reply_to.as_deref() {
        Some(parent_id) => Some(
            store
                .get_note(&task.id, parent_id)
                .await?
                .ok_or_else(|| {
                    AppError::Validation(format!("unknown parent comment: {parent_id}"))
                })?
                .author,
        ),
        None => None,
    };
    let mentions =
        rushdino_agent::team_board::parse_comment_mentions(state.pool().as_ref(), body).await?;
    let note = store
        .add_note_detailed(
            &task.id,
            rushdino_agent::team_ops::OPERATOR_ID,
            body,
            "comment",
            reply_to.as_deref(),
            mentions.clone(),
        )
        .await?;
    let (mut targets, mut should_reopen) = rushdino_agent::team_board::resolve_comment_wake_targets(
        &task,
        rushdino_agent::team_ops::OPERATOR_ID,
        &mentions,
        parent_author.as_deref(),
    );
    // An armed trigger owns the assignee wake. Switching status here would
    // cancel the wait, even when the comment was for someone else.
    if let Some(owner) = rushdino_agent::task_waits::note_resume_owner(&state.pool(), &note).await?
    {
        targets.retain(|id| id != &owner);
        should_reopen = false;
    }
    if should_reopen {
        let _ = store
            .update(
                &task.id,
                UpdateBotTaskInput {
                    status: Some("in_progress".to_owned()),
                    ..Default::default()
                },
            )
            .await?;
    }
    if !targets.is_empty() {
        let brief = rushdino_agent::team_board::comment_wake_brief(&task, "You", &note.body);
        let hierarchy = rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool());
        let engine = state.engine_opt();
        for target in targets {
            let Ok(target_agent) =
                rushdino_common::bot_identity::resolve(state.pool().as_ref(), &target).await
            else {
                continue;
            };
            let is_assignee = task.assigned_agent.as_deref() == Some(target_agent.as_str());
            if is_assignee {
                hierarchy.reset_autopull_streak(&target_agent).await?;
            }
            let reopen_here = should_reopen && is_assignee;
            if let Some(engine) = engine.as_ref() {
                engine
                    .wake_bot_for_board_comment(&task.id, &target_agent, &brief, reopen_here)
                    .await?;
            } else {
                let manager = offline_agent_manager(&state.runtime).await?;
                let Some(teammate) = manager.get(&target_agent) else {
                    continue;
                };
                let messages = AgentMessageStore::new(state.pool());
                let options = SendMessageOptions {
                    from: rushdino_agent::team_board::BOARD_SENDER.to_owned(),
                    to: target_agent,
                    content: brief.clone(),
                    state: if teammate.is_main || teammate.inbox_enabled {
                        AgentMessageState::Pending
                    } else {
                        AgentMessageState::Processed
                    },
                    kind: Some("handoff".to_owned()),
                    ..Default::default()
                };
                if reopen_here {
                    let _ = messages.send_board_task(&task.id, options).await?;
                } else {
                    let _ = messages.send_structured(options).await?;
                }
            }
        }
    }
    Ok(note)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn list_team_activity(
    state: &AppState,
    limit: i64,
    before: Option<(&str, &str)>,
    agent: Option<&str>,
    state_filter: Option<AgentMessageState>,
    since: Option<&str>,
    until: Option<&str>,
    kind_filter: Option<&str>,
    mission_filter: Option<&str>,
    exclude_root_source: Option<&str>,
) -> Result<Vec<AgentMessage>> {
    let filter = optional_bot_filter(state, agent).await?;
    let agent = filter.as_deref();
    match state.engine_opt() {
        Some(engine) => {
            engine
                .list_team_activity_messages_filtered(
                    limit,
                    before,
                    agent,
                    state_filter,
                    since,
                    until,
                    kind_filter,
                    mission_filter,
                    exclude_root_source,
                )
                .await
        }
        None => {
            AgentMessageStore::new(state.pool())
                .list_page_filtered(
                    limit,
                    before,
                    agent,
                    state_filter,
                    since,
                    until,
                    kind_filter,
                    mission_filter,
                    exclude_root_source,
                )
                .await
        }
    }
}
