use serde_json::Value;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::{
    extractor::{AnchorExtractor, DictionaryTerms},
    store::{
        link_wake_origin_in, recompute_degrees, sync_agent_message_in, sync_bot_in,
        sync_derived_record_in, sync_group_message_in, sync_observation_in,
        AgentMessageGraphRecord, BotGraphRecord, DerivedRecordGraphRecord, GroupMessageGraphRecord,
        ObservationGraphRecord,
    },
    types::{gmsg_node_id, msg_node_id},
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
        sqlx::query_scalar("SELECT DISTINCT mission_id FROM space_bindings")
            .fetch_all(pool)
            .await?;
    let bot_slugs: Vec<String> = sqlx::query_scalar("SELECT slug FROM bots")
        .fetch_all(pool)
        .await?;

    Ok(DictionaryTerms {
        subjects,
        areas: Vec::new(),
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
    let bot_rows = sqlx::query("SELECT id, slug, display_name, description, updated_at FROM bots")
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
                updated_at: row.try_get("updated_at")?,
            },
        )
        .await?;
        report.bots += 1;
    }

    // Agent messages
    let msg_rows = sqlx::query(
        "SELECT id, from_agent, to_agent, content, kind, reply_to_message_id, mission_id,
                artifact_refs_json, root_chat_conversation_id, created_at
         FROM bot_messages",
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
