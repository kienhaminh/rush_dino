//! Merging a bundle's database into the one this server has (`rushdino state import --merge`,
//! the desktop's "Merge"). Nothing this server has is deleted or overwritten: the bundle only
//! adds what it lacks. A row whose id this server already has stays this server's. A row that
//! is the same thing under another id (a Space on the same folder, the same Telegram chat, the
//! same prompt, a Memory record with the same text) is matched to this server's, and the rows
//! that point at it follow.

use std::collections::{BTreeMap, HashMap};

use rushdino_common::{AppError, Result};
use sqlx::{Row, SqliteConnection};

use super::{
    classify::{self, TableClass},
    export::COUNTED,
};

/// Tables a merge leaves as this server has them: its change feed, its Dreaming cursors and
/// its singletons.
pub(super) const KEPT_AS_IS: &[&str] = &[
    "conversation_change_meta",
    "conversation_changes",
    // Aggregated days cannot be deduplicated against live cards in another home.
    "deleted_task_counts",
    "dream_checkpoints",
    "dream_skill_checkpoints",
    "epoch_retention_state",
    "fresh_install_bootstrap",
    "heartbeat_settings",
    "memory_file_import",
    "operator",
    "task_retention_policy",
];

/// Tables keyed by a row number of their own: the bundle's rows get new numbers, and those this
/// server already has (the same values in these columns) are left out.
pub(super) const RENUMBERED: &[(&str, &[&str])] = &[
    ("bot_task_log", &["bot_id", "created_at", "task"]),
    ("dream_calibration_checks", &["route_key", "checked_at"]),
    (
        "dream_proposal_events",
        &["proposal_id", "created_at", "status", "data_json"],
    ),
    ("dream_task_refresh", &["trace_id"]),
    ("observations", &["source_id"]),
    ("service_usage", &["service", "operation", "created_at"]),
];

/// Merged first, so rows the others' triggers write (a Telegram or desktop peer's history)
/// find the bundle's own copy already in place and count as kept.
const FIRST: &[&str] = &["conversations", "messages", "dream_proposals"];

/// Columns that name a conversation.
pub(super) const CONVERSATION_REFS: &[(&str, &str)] = &[
    ("agent_loops", "origin_chat_id"),
    ("context_hub_sources", "conversation_id"),
    ("context_handoff_source_grants", "target_conversation"),
    ("context_handoff_snapshots", "scope_chat"),
    ("context_policy_turns", "conversation_id"),
    ("context_result_recoveries", "conversation_id"),
    ("agent_messages", "root_chat_conversation_id"),
    ("channels", "conversation_id"),
    ("conversation_epoch_history", "conversation_id"),
    ("conversation_epochs", "conversation_id"),
    ("conversation_feed_generations", "conversation_id"),
    ("conversations", "parent_id"),
    ("guidance_measurements", "conversation_id"),
    ("heartbeat_goals", "chat_id"),
    ("messages", "conversation_id"),
    ("peer_assignment_receipts", "conversation_id"),
    ("pinned_instructions", "conversation_id"),
    ("runtime_runs", "conversation_id"),
    ("space_files", "conversation_id"),
    ("space_results", "conversation_id"),
    ("team_rooms", "root_chat_conversation_id"),
    ("tool_invocations", "conversation_id"),
    ("trace_message_links", "conversation_id"),
    ("trace_purpose_rollups", "conversation_id"),
    ("trace_spans", "conversation_id"),
    ("usage_metrics", "conversation_id"),
    ("user_notifications", "conversation_id"),
];

/// Rows of the bundle that are the same thing as a row here under another id.
pub(super) struct Match {
    pub name: &'static str,
    pub table: &'static str,
    pub id: &'static str,
    /// Selects (the bundle's id, this server's id) from `src` (the bundle) and `main`.
    pairs: &'static str,
    /// The columns that name such a row; they are pointed at this server's row.
    pub refs: &'static [(&'static str, &'static str)],
}

/// In order: a later match may use an earlier one's pairs.
pub(super) const MATCHES: &[Match] = &[
    Match {
        name: "space",
        table: "spaces",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.spaces s JOIN main.spaces m ON m.path = s.path \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.spaces) GROUP BY s.id",
        refs: &[
            ("knowledge_revisions", "space_id"),
            ("knowledge_shares", "space_id"),
            ("knowledge_share_withdrawals", "space_id"),
            ("knowledge_reviews", "space_id"),
            ("document_reviews", "space_id"),
            ("knowledge_releases", "space_id"),
            ("knowledge_bundle_imports", "space_id"),
            ("knowledge_index_progress", "space_id"),
            ("knowledge_active_releases", "space_id"),
            ("knowledge_turn_releases", "space_id"),
            ("context_policy_bindings", "space_id"),
            ("context_promotions", "space_id"),
            ("bot_task_log", "space_id"),
            ("group_chats", "space_id"),
            ("mission_folders", "space_id"),
            ("space_edits", "space_id"),
            ("space_files", "space_id"),
            ("space_local_catalogs", "space_id"),
            ("space_local_entries", "space_id"),
            ("space_results", "space_id"),
        ],
    },
    Match {
        name: "epoch",
        table: "prompt_epochs",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.prompt_epochs s \
                JOIN main.prompt_epochs m ON m.digest = s.digest \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.prompt_epochs) \
                GROUP BY s.id",
        refs: &[
            ("conversation_epoch_history", "epoch_id"),
            ("conversation_epochs", "epoch_id"),
            ("guidance_measurements", "epoch_id"),
            ("trace_purpose_rollups", "epoch_id"),
            ("trace_spans", "epoch_id"),
        ],
    },
    Match {
        name: "channel",
        table: "channels",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.channels s JOIN main.channels m \
                ON m.platform = s.platform AND m.external_chat_id = s.external_chat_id \
                AND m.external_thread_id = s.external_thread_id \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.channels) GROUP BY s.id",
        refs: &[
            ("bot_tasks", "origin_channel_id"),
            ("channel_memory_items", "channel_id"),
            ("channel_messages", "channel_id"),
            ("channel_seats", "channel_id"),
        ],
    },
    Match {
        // The conversation of a Telegram chat both servers have is this server's.
        name: "conversation",
        table: "conversations",
        id: "id",
        pairs: "SELECT s.conversation_id, MIN(m.conversation_id) FROM src.channels s \
                JOIN main.channels m ON m.platform = s.platform \
                AND m.external_chat_id = s.external_chat_id \
                AND m.external_thread_id = s.external_thread_id \
                WHERE m.conversation_id <> s.conversation_id \
                AND s.conversation_id NOT IN (SELECT id FROM main.conversations) \
                GROUP BY s.conversation_id",
        refs: CONVERSATION_REFS,
    },
    Match {
        name: "channel_message",
        table: "channel_messages",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.channel_messages s JOIN main.channel_messages m \
                ON m.source_ref = s.source_ref OR (m.platform_message_id = s.platform_message_id \
                AND m.direction = s.direction AND m.channel_id = \
                COALESCE((SELECT new FROM temp.merge_channel WHERE old = s.channel_id), \
                s.channel_id)) \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.channel_messages) \
                GROUP BY s.id",
        refs: &[
            ("context_channel_accounts", "inbound_id"),
            ("channel_memory_items", "source_message_id"),
            ("channel_message_turns", "inbound_id"),
            ("channel_messages", "discussion_root_id"),
            ("channel_turn_runs", "inbound_id"),
            ("telegram_cards", "outbound_id"),
            ("telegram_message_media", "message_id"),
        ],
    },
    Match {
        // Memory with the same text about the same thing is this server's record.
        name: "record",
        table: "derived_records",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.derived_records s JOIN main.derived_records m \
                ON m.kind = s.kind AND m.subject = s.subject AND m.attribute = s.attribute \
                AND m.text = s.text AND m.target IS s.target AND m.memory_scope = s.memory_scope \
                AND m.team_delivery_eligible = s.team_delivery_eligible \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.derived_records) \
                GROUP BY s.id",
        refs: &[
            ("context_promotions", "record_id"),
            ("derived_record_versions", "record_id"),
            ("dream_changes", "record_id"),
            ("dream_regression_cases", "record_id"),
            ("dream_sim_entries", "record_id"),
            ("guidance_measurements", "record_id"),
        ],
    },
    Match {
        name: "observation",
        table: "observations",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.observations s \
                JOIN main.observations m ON m.source_id = s.source_id \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.observations) \
                GROUP BY s.id",
        refs: &[
            ("dream_priority_sources", "observation_id"),
            ("dream_skill_skipped_observations", "observation_id"),
            ("dream_team_nominations", "observation_id"),
        ],
    },
    Match {
        name: "dream_issue",
        table: "dream_issues",
        id: "id",
        pairs: "SELECT s.id,m.id FROM src.dream_issues s
                JOIN main.dream_issues m USING(agent_id,detector,signature,model,cohort)
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.dream_issues)",
        refs: &[
            ("dream_priority_sources", "issue_id"),
            ("dream_reviews", "issue_id"),
        ],
    },
    Match {
        name: "agenda",
        table: "dream_learning_agenda",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.dream_learning_agenda s \
                JOIN main.dream_learning_agenda m ON m.gap_key = s.gap_key \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.dream_learning_agenda) \
                GROUP BY s.id",
        refs: &[("dream_research_briefs", "agenda_id")],
    },
    Match {
        // The same pinned instruction, or the one in force for the same thing: this server's.
        name: "pin",
        table: "pinned_instructions",
        id: "id",
        pairs: "SELECT s.id, MIN(m.id) FROM src.pinned_instructions s \
                JOIN main.pinned_instructions m ON m.source_message_id = s.source_message_id \
                OR m.scoped_dedupe_key = s.scoped_dedupe_key \
                OR (s.superseded_by IS NULL AND s.removed_at IS NULL AND m.scope_owner = s.scope_owner \
                AND m.superseded_by IS NULL AND m.removed_at IS NULL \
                AND m.subject = s.subject AND m.attribute = s.attribute) \
                WHERE m.id <> s.id AND s.id NOT IN (SELECT id FROM main.pinned_instructions) \
                GROUP BY s.id",
        refs: &[
            ("dream_changes", "pin_id"),
            ("pinned_instructions", "superseded_by"),
        ],
    },
];

/// What a merge of the database added and kept, by the kinds the manifest counts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct DatabaseMerge {
    pub added: BTreeMap<String, i64>,
    pub kept: BTreeMap<String, i64>,
    /// Rows of other tables.
    pub other_added: i64,
    pub other_kept: i64,
    /// Rows left out because what they pointed at did not come along.
    pub dropped: i64,
}

/// Merges the database attached as `src` into `main` (a copy of this server's database, which
/// `conn` opened with foreign keys off).
pub(super) async fn merge_database(conn: &mut SqliteConnection) -> Result<DatabaseMerge> {
    reject_conflicting_bot_identities(conn).await?;
    let main_tables = table_names(conn, "main").await?;
    let src_tables = table_names(conn, "src").await?;
    let mut merged: Vec<&str> = classify::TABLES
        .iter()
        .filter(|(table, class)| {
            matches!(class, TableClass::Carry | TableClass::Trace)
                && !KEPT_AS_IS.contains(table)
                && main_tables.iter().any(|name| name == table)
                && src_tables.iter().any(|name| name == table)
        })
        .map(|(table, _)| *table)
        .collect();
    merged.sort_by_key(|table| {
        FIRST
            .iter()
            .position(|first| first == table)
            .unwrap_or(FIRST.len())
    });

    // A run or a Dream the bundle holds would stop at this server's update lock.
    let maintenance: Vec<(i64, i64, i64)> =
        sqlx::query_as("SELECT singleton, generation, expires_at FROM main.update_maintenance")
            .fetch_all(&mut *conn)
            .await
            .unwrap_or_default();
    sqlx::query("DELETE FROM main.update_maintenance")
        .execute(&mut *conn)
        .await
        .ok();

    let mut refs: HashMap<(&str, &str), &str> = HashMap::new();
    for found in MATCHES {
        sqlx::query(&format!(
            "CREATE TEMP TABLE \"merge_{}\" (old TEXT PRIMARY KEY, new TEXT NOT NULL)",
            found.name
        ))
        .execute(&mut *conn)
        .await?;
        // The conversations of a Telegram chat are found through its channel.
        let read = if found.name == "conversation" {
            "channels"
        } else {
            found.table
        };
        let present = [&main_tables, &src_tables]
            .iter()
            .all(|names| names.iter().any(|name| name == read));
        if present {
            sqlx::query(&format!(
                "INSERT OR IGNORE INTO temp.\"merge_{}\" (old, new) {}",
                found.name, found.pairs
            ))
            .execute(&mut *conn)
            .await?;
        }
        for (table, column) in found.refs {
            refs.insert((table, column), found.name);
        }
    }

    reject_conflicting_hub_evidence(conn).await?;
    // Save withdrawal decisions before share insert triggers can erase tombstones.
    sqlx::query("CREATE TEMP TABLE hub_withdrawals AS SELECT space_id,path,revision FROM main.knowledge_share_withdrawals UNION SELECT COALESCE((SELECT new FROM temp.merge_space WHERE old=s.space_id),s.space_id),path,revision FROM src.knowledge_share_withdrawals s")
        .execute(&mut *conn).await?;
    // A destination catalog is a single device-owned snapshot. Do not mix entries
    // from a different server into it, even when the Space IDs match.
    sqlx::query(
        "CREATE TEMP TABLE local_catalogs_before AS SELECT space_id FROM main.space_local_catalogs",
    )
    .execute(&mut *conn)
    .await?;
    let before_rows = max_rowids(conn, &merged).await?;
    let cursors_before = cursors(conn).await?;
    let mut result = DatabaseMerge::default();
    for table in &merged {
        let (incoming, added) = merge_table(conn, table, &refs).await?;
        let kept = incoming - added;
        match COUNTED.iter().find(|(_, counted)| counted == table) {
            Some((label, _)) => {
                result.added.insert((*label).to_owned(), added);
                result.kept.insert((*label).to_owned(), kept);
            }
            None => {
                result.other_added += added;
                result.other_kept += kept;
            }
        }
    }
    for table in ["context_handoff_source_grants", "context_policy_bindings"] {
        sqlx::query(&format!("UPDATE main.{table} SET revoked_at=(SELECT revoked_at FROM src.{table} WHERE id=main.{table}.id) WHERE revoked_at IS NULL AND id IN (SELECT id FROM src.{table} WHERE revoked_at IS NOT NULL)"))
            .execute(&mut *conn).await?;
    }
    // Different grant IDs can represent the same permission. A withdrawal wins
    // over a stale active copy from either side of the merge.
    sqlx::query("UPDATE main.context_handoff_source_grants AS g SET revoked_at=(SELECT MIN(r.revoked_at) FROM main.context_handoff_source_grants r WHERE r.source_id=g.source_id AND r.recipient_agent=g.recipient_agent AND r.target_conversation=g.target_conversation AND r.revoked_at IS NOT NULL) WHERE g.revoked_at IS NULL AND EXISTS(SELECT 1 FROM main.context_handoff_source_grants r WHERE r.source_id=g.source_id AND r.recipient_agent=g.recipient_agent AND r.target_conversation=g.target_conversation AND r.revoked_at IS NOT NULL)").execute(&mut *conn).await?;
    sqlx::query("UPDATE main.context_policy_bindings AS g SET revoked_at=(SELECT MIN(r.revoked_at) FROM main.context_policy_bindings r WHERE r.subject_kind=g.subject_kind AND r.subject_id=g.subject_id AND r.scope_kind=g.scope_kind AND r.scope_id=g.scope_id AND r.topic=g.topic AND r.locked=g.locked AND r.space_id=g.space_id AND r.path=g.path AND r.revision=g.revision AND r.revoked_at IS NOT NULL) WHERE g.revoked_at IS NULL AND EXISTS(SELECT 1 FROM main.context_policy_bindings r WHERE r.subject_kind=g.subject_kind AND r.subject_id=g.subject_id AND r.scope_kind=g.scope_kind AND r.scope_id=g.scope_id AND r.topic=g.topic AND r.locked=g.locked AND r.space_id=g.space_id AND r.path=g.path AND r.revision=g.revision AND r.revoked_at IS NOT NULL)").execute(&mut *conn).await?;
    sqlx::query(
        "INSERT OR IGNORE INTO main.knowledge_share_withdrawals SELECT * FROM temp.hub_withdrawals",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM main.knowledge_shares WHERE (space_id,path,revision) IN (SELECT space_id,path,revision FROM temp.hub_withdrawals)").execute(&mut *conn).await?;
    sqlx::query("DROP TABLE temp.hub_withdrawals")
        .execute(&mut *conn)
        .await?;
    result.dropped = drop_dangling(conn, &merged, &before_rows).await?;
    super::context::verify(conn).await?;
    advance_cursors(conn, &cursors_before).await?;

    for (singleton, generation, expires_at) in maintenance {
        sqlx::query(
            "INSERT OR REPLACE INTO main.update_maintenance (singleton, generation, expires_at) \
             VALUES (?1, ?2, ?3)",
        )
        .bind(singleton)
        .bind(generation)
        .bind(expires_at)
        .execute(&mut *conn)
        .await?;
    }
    for found in MATCHES {
        sqlx::query(&format!("DROP TABLE temp.\"merge_{}\"", found.name))
            .execute(&mut *conn)
            .await?;
    }
    Ok(result)
}

/// Evidence and source IDs are capabilities. Never attach incoming references to a
/// different local object just because a primary key happens to collide.
/// A UUID is a bot lifetime, not an alias for another server's bot. Merging
/// distinct Main bots or duplicate slugs would otherwise drop rows or combine
/// private files and credentials under an unrelated identity.
pub(super) async fn reject_conflicting_bot_identities(conn: &mut SqliteConnection) -> Result<()> {
    let distinct_main: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM main.bots m JOIN src.bots s ON m.is_main=1 AND s.is_main=1 WHERE m.id <> s.id)",
    ).fetch_one(&mut *conn).await?;
    if distinct_main {
        return Err(AppError::Conflict("Cannot merge states with different Main bot identities; restore the backup instead or merge states descended from the same home".into()));
    }
    let conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM main.bots m JOIN src.bots s ON (m.slug = s.slug COLLATE NOCASE AND m.id <> s.id) OR (m.id = s.id AND m.is_main <> s.is_main))",
    ).fetch_one(&mut *conn).await?;
    if conflict {
        return Err(AppError::Conflict("Cannot merge states with conflicting bot slugs or Main roles; bot identities must remain separate".into()));
    }
    let services_conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM main.bot_service_identities m JOIN src.bot_service_identities s ON (m.account_id=s.account_id AND m.service_key=s.service_key AND m.service_identity_id<>s.service_identity_id) OR (m.service_identity_id=s.service_identity_id AND (m.account_id<>s.account_id OR m.service_key<>s.service_key)))",
    ).fetch_one(&mut *conn).await?;
    if services_conflict {
        return Err(AppError::Conflict(
            "Cannot merge conflicting bot service identities".into(),
        ));
    }
    Ok(())
}

async fn reject_conflicting_hub_evidence(conn: &mut SqliteConnection) -> Result<()> {
    for table in [
        "context_hub_sources",
        "context_hub_pieces",
        "context_handoffs",
        "context_handoff_revisions",
        "context_handoff_snapshots",
        "context_handoff_run_events",
        "context_policy_turns",
        "context_result_receipts",
        "knowledge_releases",
        "knowledge_revisions",
        "knowledge_turn_releases",
    ] {
        let columns = sqlx::query(&format!("PRAGMA main.table_info(\"{table}\")"))
            .fetch_all(&mut *conn)
            .await?;
        let keys = columns
            .iter()
            .filter(|row| row.get::<i64, _>("pk") > 0)
            .map(|row| row.get::<String, _>("name"))
            .collect::<Vec<_>>();
        let joined = keys
            .iter()
            .map(|key| format!("m.\"{key}\" IS s.\"{key}\""))
            .collect::<Vec<_>>()
            .join(" AND ");
        let equal = columns
            .iter()
            .map(|row| {
                let name: String = row.get("name");
                format!("m.\"{name}\" IS s.\"{name}\"")
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let conflict: bool = sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM main.\"{table}\" m JOIN src.\"{table}\" s ON {joined} WHERE NOT ({equal}))"))
            .fetch_one(&mut *conn).await?;
        if conflict {
            return Err(rushdino_common::AppError::Validation(format!(
                "Cannot merge conflicting Context Hub evidence in {table}"
            )));
        }
    }
    let conflict: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM main.context_handoff_snapshots m JOIN src.context_handoff_snapshots s ON s.event_id=m.event_id WHERE EXISTS(SELECT revision_id FROM main.context_handoff_snapshot_revisions WHERE event_id=m.event_id EXCEPT SELECT revision_id FROM src.context_handoff_snapshot_revisions WHERE event_id=s.event_id) OR EXISTS(SELECT revision_id FROM src.context_handoff_snapshot_revisions WHERE event_id=s.event_id EXCEPT SELECT revision_id FROM main.context_handoff_snapshot_revisions WHERE event_id=m.event_id))")
        .fetch_one(&mut *conn).await?;
    if conflict {
        return Err(rushdino_common::AppError::Validation(
            "Cannot merge conflicting handoff snapshots".into(),
        ));
    }
    let conflict: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM main.context_policy_turns m JOIN src.context_policy_turns s ON s.event_id=m.event_id WHERE EXISTS(SELECT space_id,release_id FROM main.knowledge_turn_releases WHERE event_id=m.event_id EXCEPT SELECT space_id,release_id FROM src.knowledge_turn_releases WHERE event_id=s.event_id) OR EXISTS(SELECT space_id,release_id FROM src.knowledge_turn_releases WHERE event_id=s.event_id EXCEPT SELECT space_id,release_id FROM main.knowledge_turn_releases WHERE event_id=m.event_id))")
        .fetch_one(&mut *conn).await?;
    if conflict {
        return Err(rushdino_common::AppError::Validation(
            "Cannot merge conflicting Knowledge turn selections".into(),
        ));
    }
    Ok(())
}

async fn table_names(conn: &mut SqliteConnection, schema: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT name FROM {schema}.sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'"
    ))
    .fetch_all(&mut *conn)
    .await?)
}

/// A table's columns: name, and whether it is the table's own row number.
async fn columns(
    conn: &mut SqliteConnection,
    schema: &str,
    table: &str,
) -> Result<Vec<(String, bool)>> {
    let rows = sqlx::query(&format!("PRAGMA {schema}.table_info(\"{table}\")"))
        .fetch_all(&mut *conn)
        .await?;
    let keys = rows
        .iter()
        .filter(|row| row.get::<i64, _>("pk") > 0)
        .count();
    Ok(rows
        .iter()
        .map(|row| {
            let kind: String = row.get("type");
            let row_number =
                keys == 1 && row.get::<i64, _>("pk") == 1 && kind.eq_ignore_ascii_case("INTEGER");
            (row.get::<String, _>("name"), row_number)
        })
        .collect())
}

/// Adds the bundle's rows of `table` this server lacks; returns how many the bundle had and how
/// many were added.
async fn merge_table(
    conn: &mut SqliteConnection,
    table: &str,
    refs: &HashMap<(&str, &str), &str>,
) -> Result<(i64, i64)> {
    let src_columns = columns(conn, "src", table).await?;
    let renumbered = RENUMBERED
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, keys)| *keys);
    let mut names = Vec::new();
    let mut values = Vec::new();
    for (column, row_number) in columns(conn, "main", table).await? {
        if !src_columns.iter().any(|(name, _)| *name == column)
            || (row_number && renumbered.is_some())
        {
            continue;
        }
        let scope = match (table, column.as_str()) {
            ("context_handoffs", "scope_id") => Some("CASE s.scope_kind WHEN 'chat' THEN COALESCE((SELECT new FROM temp.merge_conversation WHERE old=s.scope_id),s.scope_id) WHEN 'space' THEN COALESCE((SELECT new FROM temp.merge_space WHERE old=s.scope_id),s.scope_id) ELSE s.scope_id END"),
            ("context_policy_bindings", "scope_id") => Some("CASE s.scope_kind WHEN 'conversation' THEN COALESCE((SELECT new FROM temp.merge_conversation WHERE old=s.scope_id),s.scope_id) WHEN 'space' THEN COALESCE((SELECT new FROM temp.merge_space WHERE old=s.scope_id),s.scope_id) WHEN 'channel' THEN COALESCE((SELECT new FROM temp.merge_channel WHERE old=s.scope_id),s.scope_id) ELSE s.scope_id END"),
            _ => None,
        };
        values.push(match (scope, refs.get(&(table, column.as_str()))) {
            (Some(expression), _) => expression.to_owned(),
            (None, Some(found)) => format!(
                "COALESCE((SELECT new FROM temp.\"merge_{found}\" WHERE old = s.\"{column}\"), \
                 s.\"{column}\")"
            ),
            // A copied bundle has its heartbeat switched off. Importing it into an already
            // running installation must not start the source's watches on a second server.
            (None, None) if table == "heartbeat_goals" && column == "status" => {
                "CASE WHEN s.status = 'active' AND (SELECT enabled FROM src.heartbeat_settings WHERE id = 1) = 0 \
                 THEN 'paused' ELSE s.status END".to_owned()
            }
            (None, None) => format!("s.\"{column}\""),
        });
        names.push(format!("\"{column}\""));
    }
    let incoming: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM src.\"{table}\""))
        .fetch_one(&mut *conn)
        .await?;
    if names.is_empty() || incoming == 0 {
        return Ok((incoming, 0));
    }
    let mut conditions: Vec<String> = MATCHES
        .iter()
        .filter(|found| found.table == table)
        .map(|found| {
            format!(
                "s.\"{}\" NOT IN (SELECT old FROM temp.\"merge_{}\")",
                found.id, found.name
            )
        })
        .collect();
    if table == "space_local_entries" {
        conditions.push("NOT EXISTS (SELECT 1 FROM temp.local_catalogs_before WHERE space_id=COALESCE((SELECT new FROM temp.merge_space WHERE old=s.space_id),s.space_id))".to_owned());
    }
    if let Some(keys) = renumbered {
        let same = keys
            .iter()
            .map(|key| format!("m.\"{key}\" IS s.\"{key}\""))
            .collect::<Vec<_>>()
            .join(" AND ");
        conditions.push(format!(
            "NOT EXISTS (SELECT 1 FROM main.\"{table}\" m WHERE {same})"
        ));
    }
    let filter = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    let added = sqlx::query(&format!(
        "INSERT OR IGNORE INTO main.\"{table}\" ({}) SELECT {} FROM src.\"{table}\" AS s{filter}",
        names.join(", "),
        values.join(", ")
    ))
    .execute(&mut *conn)
    .await?
    .rows_affected() as i64;
    Ok((incoming, added))
}

async fn max_rowids(conn: &mut SqliteConnection, merged: &[&str]) -> Result<HashMap<String, i64>> {
    let mut max = HashMap::new();
    for table in merged {
        let rowid: i64 = sqlx::query_scalar(&format!(
            "SELECT COALESCE(MAX(rowid), 0) FROM main.\"{table}\""
        ))
        .fetch_one(&mut *conn)
        .await?;
        max.insert((*table).to_owned(), rowid);
    }
    Ok(max)
}

/// Takes out added rows that point at a row this server does not have (one whose place a row of
/// its own took), the way their foreign key says: a column that may be emptied is emptied, any
/// other row is left out. Returns the rows left out.
async fn drop_dangling(
    conn: &mut SqliteConnection,
    merged: &[&str],
    before: &HashMap<String, i64>,
) -> Result<i64> {
    let mut dropped = 0;
    // Leaving a row out can leave another dangling; a few rounds settle it.
    for _ in 0..8 {
        let mut changed = false;
        for table in merged {
            let since = before.get(*table).copied().unwrap_or_default();
            let found = sqlx::query(&format!("PRAGMA main.foreign_key_check(\"{table}\")"))
                .fetch_all(&mut *conn)
                .await?;
            let violations: Vec<(i64, i64)> = found
                .iter()
                .filter_map(|row| {
                    let rowid = row.try_get::<Option<i64>, _>("rowid").ok().flatten();
                    let key: i64 = row.try_get("fkid").ok()?;
                    rowid
                        .filter(|rowid| *rowid > since)
                        .map(|rowid| (rowid, key))
                })
                .collect();
            if violations.is_empty() {
                continue;
            }
            let keys = sqlx::query(&format!("PRAGMA main.foreign_key_list(\"{table}\")"))
                .fetch_all(&mut *conn)
                .await?;
            for (rowid, key) in violations {
                let column = keys
                    .iter()
                    .find(|row| row.get::<i64, _>("id") == key)
                    .filter(|row| row.get::<String, _>("on_delete") == "SET NULL")
                    .map(|row| row.get::<String, _>("from"));
                let emptied = match column {
                    Some(column) => sqlx::query(&format!(
                        "UPDATE OR IGNORE main.\"{table}\" SET \"{column}\" = NULL WHERE rowid = ?1"
                    ))
                    .bind(rowid)
                    .execute(&mut *conn)
                    .await
                    .map(|done| done.rows_affected() > 0)
                    .unwrap_or(false),
                    None => false,
                };
                if !emptied {
                    sqlx::query(&format!("DELETE FROM main.\"{table}\" WHERE rowid = ?1"))
                        .bind(rowid)
                        .execute(&mut *conn)
                        .await?;
                    dropped += 1;
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(dropped)
}

/// How far this server's Dreaming read (its cursors) and the newest rows it could read.
struct Cursors {
    messages: i64,
    tool_logs: i64,
    observations: i64,
}

async fn cursors(conn: &mut SqliteConnection) -> Result<Cursors> {
    let newest = |sql: &'static str| sqlx::query_scalar::<_, i64>(sql);
    Ok(Cursors {
        messages: newest("SELECT COALESCE(MAX(rowid), 0) FROM main.messages")
            .fetch_one(&mut *conn)
            .await?,
        tool_logs: newest("SELECT COALESCE(MAX(rowid), 0) FROM main.tool_logs")
            .fetch_one(&mut *conn)
            .await?,
        observations: newest("SELECT COALESCE(MAX(sequence), 0) FROM main.observations")
            .fetch_one(&mut *conn)
            .await?,
    })
}

/// The bundle's history was dreamed on its own server, and its Memory came with it: where this
/// server's Dreaming had read everything, it goes on from the merged rows' end rather than
/// reading them again.
async fn advance_cursors(conn: &mut SqliteConnection, before: &Cursors) -> Result<()> {
    let after = cursors(conn).await?;
    for (column, was, now) in [
        ("message_rowid", before.messages, after.messages),
        ("measured_rowid", before.messages, after.messages),
        ("tool_rowid", before.tool_logs, after.tool_logs),
        (
            "observation_sequence",
            before.observations,
            after.observations,
        ),
    ] {
        sqlx::query(&format!(
            "UPDATE main.dream_checkpoints SET \"{column}\" = ?2 WHERE \"{column}\" >= ?1"
        ))
        .bind(was)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "UPDATE main.dream_skill_checkpoints SET through_sequence = ?2 \
         WHERE through_sequence >= ?1",
    )
    .bind(before.observations)
    .bind(after.observations)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// How the operator reads a kind the manifest counts.
fn kind_words(label: &str, count: i64) -> String {
    let (one, many) = match label {
        "bots" => ("bot", "bots"),
        "conversations" => ("chat", "chats"),
        "messages" => ("message", "messages"),
        "memory" => ("Memory record", "Memory records"),
        "tasks" => ("task", "tasks"),
        "spaces" => ("Space", "Spaces"),
        "teamRooms" => ("team room", "team rooms"),
        "channels" => ("Telegram chat", "Telegram chats"),
        "routines" => ("routine", "routines"),
        _ => ("record", "records"),
    };
    format!("{} {}", grouped(count), if count == 1 { one } else { many })
}

/// 12345 as "12,345".
fn grouped(count: i64) -> String {
    let digits = count.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    if count < 0 {
        out.insert(0, '-');
    }
    out
}

fn sentence_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn counts(by_kind: &BTreeMap<String, i64>, other: i64) -> Vec<String> {
    let mut parts: Vec<String> = COUNTED
        .iter()
        .filter_map(|(label, _)| {
            let count = by_kind.get(*label).copied().unwrap_or_default();
            (count > 0).then(|| kind_words(label, count))
        })
        .collect();
    if other > 0 {
        parts.push(format!(
            "{} other {}",
            grouped(other),
            if other == 1 { "record" } else { "records" }
        ));
    }
    parts
}

/// Names, at most a handful, then how many more.
fn some_names(names: &[String]) -> String {
    const SHOWN: usize = 6;
    let mut shown: Vec<String> = names.iter().take(SHOWN).cloned().collect();
    if names.len() > SHOWN {
        shown.push(format!("{} more", names.len() - SHOWN));
    }
    sentence_list(&shown)
}

/// What a merge did, for the operator. The report around it names both servers.
pub(super) fn notes(
    database: &DatabaseMerge,
    files: super::merge_home::FilesMerge,
    settings: &[String],
    secrets: &[String],
) -> Vec<String> {
    let mut notes = Vec::new();
    let added = counts(&database.added, database.other_added);
    if added.is_empty() && files.added == 0 && settings.is_empty() && secrets.is_empty() {
        notes.push("Nothing new came in: this server already had all of it.".to_owned());
    } else if !added.is_empty() {
        notes.push(format!("Added {}.", sentence_list(&added)));
    }
    let kept = counts(&database.kept, database.other_kept);
    if !kept.is_empty() {
        notes.push(format!(
            "Kept this server's version of what both had (the same id or the same content): {}.",
            sentence_list(&kept)
        ));
    }
    if database.dropped > 0 {
        notes.push(format!(
            "Left out {} {} that pointed at something this server keeps in its own version.",
            database.dropped,
            if database.dropped == 1 {
                "record"
            } else {
                "records"
            }
        ));
    }
    let file_count = |count: u64| format!("{count} {}", if count == 1 { "file" } else { "files" });
    match (files.added, files.kept) {
        (0, 0) => {}
        (added, 0) => notes.push(format!("Added {}.", file_count(added))),
        (0, kept) => notes.push(format!(
            "Kept this server's copy of {} both had.",
            file_count(kept)
        )),
        (added, kept) => notes.push(format!(
            "Added {} and kept this server's copy of {} both had.",
            file_count(added),
            file_count(kept)
        )),
    }
    if !settings.is_empty() {
        notes.push(format!(
            "Filled in settings this server lacked: {}.",
            some_names(settings)
        ));
    }
    if !secrets.is_empty() {
        notes.push(format!(
            "Filled in secrets this server lacked: {}.",
            some_names(secrets)
        ));
    }
    notes
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
