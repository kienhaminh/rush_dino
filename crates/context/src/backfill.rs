use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::{
    extractor::{AnchorExtractor, DictionaryTerms},
    store::{
        link_wake_origin_in, recompute_degrees, sync_agent_message_in, sync_bot_in,
        sync_group_message_in, AgentMessageGraphRecord, BotGraphRecord, GroupMessageGraphRecord,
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
}

fn parse_string_vec(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

pub async fn load_dictionary_terms(pool: &SqlitePool) -> Result<DictionaryTerms> {
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT mission_id FROM space_bindings")
            .fetch_all(pool)
            .await?;
    let bot_slugs: Vec<String> = sqlx::query_scalar("SELECT slug FROM bots")
        .fetch_all(pool)
        .await?;

    Ok(DictionaryTerms {
        subjects: Vec::new(),
        areas: Vec::new(),
        missions,
        bot_slugs,
    })
}

/// Idempotent full backfill of all existing RushDino operational tables into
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

    tx.commit().await?;
    recompute_degrees(pool).await?;
    Ok(report)
}
