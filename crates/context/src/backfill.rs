use serde_json::Value;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::{
    extractor::{AnchorExtractor, DictionaryTerms},
    store::{
        link_wake_origin_in, recompute_degrees, sync_agent_message_in, sync_bot_in,
        sync_bot_task_in, sync_derived_record_in, sync_document_review_in, sync_group_message_in,
        sync_handoff_revision_in, sync_observation_in, sync_task_evidence_in, sync_task_note_in,
        sync_task_wait_in, AgentMessageGraphRecord, BotGraphRecord, DerivedRecordGraphRecord,
        DocumentReviewGraphRecord, GroupMessageGraphRecord, HandoffGraphRecord,
        ObservationGraphRecord, TaskGraphRecord, TaskNoteGraphRecord, TaskWaitGraphRecord,
    },
    types::{gmsg_node_id, msg_node_id, task_node_id, ScopeKind},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackfillReport {
    pub bots: usize,
    pub tasks: usize,
    pub waits: usize,
    pub evidence: usize,
    pub reviews: usize,
    pub notes: usize,
    pub agent_messages: usize,
    pub group_messages: usize,
    pub group_wakes: usize,
    pub handoff_revisions: usize,
    pub observations: usize,
    pub derived_records: usize,
}

fn parse_string_vec(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

pub async fn load_dictionary_terms(pool: &SqlitePool) -> Result<DictionaryTerms> {
    let subjects: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT subject FROM derived_records WHERE status = 'active' AND subject <> ''",
    )
    .fetch_all(pool)
    .await?;
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT mission_id FROM mission_folders")
            .fetch_all(pool)
            .await?;
    let bot_slugs: Vec<String> = sqlx::query_scalar("SELECT slug FROM bots")
        .fetch_all(pool)
        .await?;
    let area_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT areas_json, labels_json FROM bot_tasks")
            .fetch_all(pool)
            .await?;

    let mut areas = Vec::new();
    for (a_json, l_json) in area_rows {
        areas.extend(parse_string_vec(&a_json));
        areas.extend(parse_string_vec(&l_json));
    }

    Ok(DictionaryTerms {
        subjects,
        areas,
        missions,
        bot_slugs,
    })
}

/// Idempotent full backfill of all existing RushDino operational and memory tables into
/// `kg_nodes` and `kg_edges`, followed by exact degree recomputation.
pub async fn backfill_all(pool: &SqlitePool) -> Result<BackfillReport> {
    let terms = load_dictionary_terms(pool).await?;
    let extractor = AnchorExtractor::new(None, terms);
    let mut report = BackfillReport::default();

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    // 1. Bots
    let bot_rows =
        sqlx::query("SELECT id, slug, display_name, description, reports_to, updated_at FROM bots")
            .fetch_all(&mut *tx)
            .await?;
    for row in bot_rows {
        sync_bot_in(
            &mut tx,
            &BotGraphRecord {
                id: row.try_get("id")?,
                slug: row.try_get("slug")?,
                display_name: row.try_get("display_name")?,
                description: row.try_get("description")?,
                reports_to: row.try_get("reports_to")?,
                updated_at: row.try_get("updated_at")?,
            },
        )
        .await?;
        report.bots += 1;
    }

    // 2. Tasks
    let task_rows = sqlx::query(
        "SELECT id, title, description, status, assigned_agent, parent_id, origin_group_id,
                origin_channel_id, last_message_id, areas_json, labels_json, created_at, updated_at
         FROM bot_tasks",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in task_rows {
        let areas_raw: String = row.try_get("areas_json")?;
        let labels_raw: String = row.try_get("labels_json")?;
        sync_bot_task_in(
            &mut tx,
            &TaskGraphRecord {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                description: row.try_get("description")?,
                status: row.try_get("status")?,
                assigned_agent: row.try_get("assigned_agent")?,
                parent_id: row.try_get("parent_id")?,
                origin_group_id: row.try_get("origin_group_id")?,
                origin_channel_id: row.try_get("origin_channel_id")?,
                last_message_id: row.try_get("last_message_id")?,
                areas: parse_string_vec(&areas_raw),
                labels: parse_string_vec(&labels_raw),
                mission_id: None,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
            },
            &extractor,
        )
        .await?;
        report.tasks += 1;
    }

    // 3. Task waits
    let wait_rows = sqlx::query(
        "SELECT task_id, owner, waiting_for, dependency_id, review_id, reason, state, created_at
         FROM task_waits",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in wait_rows {
        sync_task_wait_in(
            &mut tx,
            &TaskWaitGraphRecord {
                task_id: row.try_get("task_id")?,
                owner: row.try_get("owner")?,
                waiting_for: row.try_get("waiting_for")?,
                dependency_id: row.try_get("dependency_id")?,
                review_id: row.try_get("review_id")?,
                reason: row.try_get("reason")?,
                state: row.try_get("state")?,
                created_at: row.try_get("created_at")?,
            },
        )
        .await?;
        report.waits += 1;
    }

    // 4. Task evidence
    let ev_rows = sqlx::query(
        "SELECT e.task_id, e.urls_json, e.merged_json, e.recorded_at,
                t.origin_group_id, t.origin_channel_id
         FROM task_evidence e
         LEFT JOIN bot_tasks t ON t.id = e.task_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in ev_rows {
        let task_id: String = row.try_get("task_id")?;
        let urls_raw: String = row.try_get("urls_json")?;
        let merged_raw: String = row.try_get("merged_json")?;
        let recorded_at: String = row.try_get("recorded_at")?;
        let group: Option<String> = row.try_get("origin_group_id")?;
        let chan: Option<String> = row.try_get("origin_channel_id")?;
        let (sk, sid) = if let Some(g) = group.filter(|s| !s.is_empty()) {
            (ScopeKind::Group, g)
        } else if let Some(c) = chan.filter(|s| !s.is_empty()) {
            (ScopeKind::Channel, c)
        } else {
            (ScopeKind::Team, String::new())
        };
        sync_task_evidence_in(
            &mut tx,
            &task_id,
            &parse_string_vec(&urls_raw),
            &parse_string_vec(&merged_raw),
            sk,
            &sid,
            &recorded_at,
        )
        .await?;
        report.evidence += 1;
    }

    // 5. Document reviews
    let rev_rows = sqlx::query(
        "SELECT id, space_id, path, task_id, reviewer, status, comment, COALESCE(decided_at, created_at) AS event_at
         FROM document_reviews",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in rev_rows {
        sync_document_review_in(
            &mut tx,
            &DocumentReviewGraphRecord {
                id: row.try_get("id")?,
                space_id: row.try_get("space_id")?,
                path: row.try_get("path")?,
                task_id: row.try_get("task_id")?,
                reviewer: row.try_get("reviewer")?,
                status: row.try_get("status")?,
                comment: row.try_get("comment")?,
                event_at: row.try_get("event_at")?,
            },
        )
        .await?;
        report.reviews += 1;
    }

    // 6. Task notes
    let note_rows = sqlx::query(
        "SELECT id, task_id, author, body, kind, reply_to_note_id, created_at FROM bot_task_notes",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in note_rows {
        sync_task_note_in(
            &mut tx,
            &TaskNoteGraphRecord {
                id: row.try_get("id")?,
                task_id: row.try_get("task_id")?,
                author: row.try_get("author")?,
                body: row.try_get("body")?,
                kind: row.try_get("kind")?,
                reply_to_note_id: row.try_get("reply_to_note_id")?,
                created_at: row.try_get("created_at")?,
            },
            &extractor,
        )
        .await?;
        report.notes += 1;
    }

    // 7. Agent messages
    let msg_rows = sqlx::query(
        "SELECT id, from_agent, to_agent, content, kind, reply_to_message_id, mission_id,
                artifact_refs_json, root_chat_conversation_id, created_at
         FROM agent_messages",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in msg_rows {
        let refs_raw: Option<String> = row.try_get("artifact_refs_json")?;
        sync_agent_message_in(
            &mut tx,
            &AgentMessageGraphRecord {
                id: row.try_get("id")?,
                from_agent: row.try_get("from_agent")?,
                to_agent: row.try_get("to_agent")?,
                content: row.try_get("content")?,
                kind: row.try_get("kind")?,
                reply_to_message_id: row.try_get("reply_to_message_id")?,
                mission_id: row.try_get("mission_id")?,
                artifact_refs: refs_raw
                    .as_deref()
                    .map(parse_string_vec)
                    .unwrap_or_default(),
                root_chat_conversation_id: row.try_get("root_chat_conversation_id")?,
                created_at: row.try_get("created_at")?,
            },
            &extractor,
        )
        .await?;
        report.agent_messages += 1;
    }

    // 8. Group messages & wakes
    let gmsg_rows =
        sqlx::query("SELECT id, group_id, author, body, parent_id, created_at FROM group_messages")
            .fetch_all(&mut *tx)
            .await?;
    for row in gmsg_rows {
        sync_group_message_in(
            &mut tx,
            &GroupMessageGraphRecord {
                id: row.try_get("id")?,
                group_id: row.try_get("group_id")?,
                author: row.try_get("author")?,
                body: row.try_get("body")?,
                parent_id: row.try_get("parent_id")?,
                created_at: row.try_get("created_at")?,
            },
            &extractor,
        )
        .await?;
        report.group_messages += 1;
    }

    let wake_rows = sqlx::query(
        "SELECT message_id, group_message_id, created_at FROM group_wakes WHERE cancelled = 0",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in wake_rows {
        let msg_id: String = row.try_get("message_id")?;
        let gmsg_id: String = row.try_get("group_message_id")?;
        let created_at: String = row.try_get("created_at")?;
        link_wake_origin_in(
            &mut tx,
            &msg_node_id(&msg_id),
            "woke_from",
            &gmsg_node_id(&gmsg_id),
            &created_at,
        )
        .await?;
        report.group_wakes += 1;
    }

    // Also link group tasks with their origin group message when known via last_message_id -> group_wakes
    let task_wake_rows = sqlx::query(
        "SELECT t.id AS task_id, w.group_message_id, t.created_at
         FROM bot_tasks t
         JOIN group_wakes w ON w.message_id = t.last_message_id
         WHERE w.cancelled = 0",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in task_wake_rows {
        let task_id: String = row.try_get("task_id")?;
        let gmsg_id: String = row.try_get("group_message_id")?;
        let created_at: String = row.try_get("created_at")?;
        link_wake_origin_in(
            &mut tx,
            &task_node_id(&task_id),
            "spawned_by",
            &gmsg_node_id(&gmsg_id),
            &created_at,
        )
        .await?;
    }

    // 9. Context handoff revisions
    let handoff_rows = sqlx::query(
        "SELECT r.id AS revision_id, r.parent_revision, h.recipient, r.author,
                h.scope_kind, h.scope_id, r.content, r.created_at
         FROM context_handoff_revisions r
         JOIN context_handoffs h ON h.id = r.handoff_id
         ORDER BY r.created_at ASC",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in handoff_rows {
        sync_handoff_revision_in(
            &mut tx,
            &HandoffGraphRecord {
                revision_id: row.try_get("revision_id")?,
                parent_revision: row.try_get("parent_revision")?,
                recipient: row.try_get("recipient")?,
                author: row.try_get("author")?,
                scope_kind: row.try_get("scope_kind")?,
                scope_id: row.try_get("scope_id")?,
                content: row.try_get("content")?,
                created_at: row.try_get("created_at")?,
            },
        )
        .await?;
        report.handoff_revisions += 1;
    }

    // 10. Observations
    let obs_rows = sqlx::query(
        "SELECT id, provenance, kind, content, evidence_json, created_at FROM observations",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in obs_rows {
        let ev_raw: String = row.try_get("evidence_json")?;
        let ev: Value = serde_json::from_str(&ev_raw).unwrap_or(Value::Null);
        let agent_id = ev.get("agentId").and_then(Value::as_str).map(str::to_owned);
        let message_id = ev
            .get("messageId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let third_party_quotes = ev
            .get("thirdPartyQuotes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        sync_observation_in(
            &mut tx,
            &ObservationGraphRecord {
                id: row.try_get("id")?,
                provenance: row.try_get("provenance")?,
                kind: row.try_get("kind")?,
                content: row.try_get("content")?,
                agent_id,
                message_id,
                third_party_quotes,
                created_at: row.try_get("created_at")?,
            },
            &extractor,
        )
        .await?;
        report.observations += 1;
    }

    // 11. Derived records
    let mem_rows = sqlx::query(
        "SELECT id, kind, subject, memory_scope, tier, text, status, evidence_json,
                team_delivery_eligible, created_at, updated_at
         FROM derived_records",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in mem_rows {
        let ev_raw: String = row.try_get("evidence_json")?;
        let eligible: i64 = row.try_get("team_delivery_eligible")?;
        sync_derived_record_in(
            &mut tx,
            &DerivedRecordGraphRecord {
                id: row.try_get("id")?,
                kind: row.try_get("kind")?,
                subject: row.try_get("subject")?,
                memory_scope: row.try_get("memory_scope")?,
                tier: row.try_get("tier")?,
                text: row.try_get("text")?,
                status: row.try_get("status")?,
                evidence: parse_string_vec(&ev_raw),
                team_delivery_eligible: eligible == 1,
                supersedes_id: None,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
            },
            &extractor,
        )
        .await?;
        report.derived_records += 1;
    }

    tx.commit().await?;
    recompute_degrees(pool).await?;
    Ok(report)
}
