//! Re-key structured references to legacy bot identities during the UUID migration.
//! The caller supplies `bot_rekey` and owns the enclosing deferred-FK transaction.
use sqlx::SqliteConnection;

pub(super) async fn rekey(conn: &mut SqliteConnection) -> crate::Result<()> {
    // Only conversations whose identity is generated from the bot ID are renamed.
    // Checking creation time prevents attaching an earlier deleted bot's chat to a
    // later bot that happened to reuse its slug.
    sqlx::query("CREATE TEMP TABLE bot_conversation_rekey (old_id TEXT PRIMARY KEY, new_id TEXT UNIQUE NOT NULL)")
        .execute(&mut *conn).await?;
    sqlx::query(
        "INSERT INTO bot_conversation_rekey SELECT c.id, \
         CASE WHEN c.id=b.old_id THEN b.new_id WHEN c.id = 'desktop-peer:' || b.old_id THEN 'desktop-peer:' || b.new_id \
              WHEN substr(c.id, 1, length('telegram-dm:' || b.old_id || ':')) = 'telegram-dm:' || b.old_id || ':' THEN 'telegram-dm:' || b.new_id || substr(c.id, length('telegram-dm:' || b.old_id) + 1) \
              ELSE 'inbox-' || b.new_id || substr(c.id, length('inbox-' || b.old_id) + 1) END \
         FROM conversations c JOIN bot_rekey b ON \
         ((c.id=b.old_id AND c.kind='agent' AND c.source='agent') OR c.id = 'desktop-peer:' || b.old_id OR substr(c.id, 1, length('telegram-dm:' || b.old_id || ':')) = 'telegram-dm:' || b.old_id || ':' OR c.id = 'inbox-' || b.old_id OR substr(c.id, 1, length('inbox-' || b.old_id || '@')) = 'inbox-' || b.old_id || '@') \
         WHERE COALESCE(julianday(c.created_at) >= julianday(b.created_at), 0)"
    ).execute(&mut *conn).await?;

    // Queue keys encode the recipient followed by an optional origin. Rewrite
    // only rows from the current lifetime, and keep the origin suffix intact.
    sqlx::query("UPDATE agent_messages SET queue_key = (SELECT new_id || substr(queue_key, length(old_id) + 1) FROM bot_rekey b WHERE to_agent = b.old_id AND (queue_key = b.old_id OR substr(queue_key, 1, length(b.old_id) + 1) = b.old_id || '@') AND COALESCE(julianday(agent_messages.created_at) >= julianday(b.created_at), 0)) WHERE EXISTS (SELECT 1 FROM bot_rekey b WHERE to_agent = b.old_id AND (queue_key = b.old_id OR substr(queue_key, 1, length(b.old_id) + 1) = b.old_id || '@') AND COALESCE(julianday(agent_messages.created_at) >= julianday(b.created_at), 0))")
        .execute(&mut *conn).await?;
    // Origin IDs in queue and inbox IDs can themselves be peer chats.
    for (table, column, prefix) in [
        ("agent_messages", "queue_key", ""),
        ("bot_conversation_rekey", "new_id", "inbox-"),
    ] {
        let sql = format!("UPDATE {table} SET {column} = substr({column}, 1, instr({column}, '@')) || (SELECT new_id FROM bot_conversation_rekey m WHERE m.old_id = substr({table}.{column}, instr({table}.{column}, '@') + 1)) WHERE instr({column}, '@') > 0 AND EXISTS (SELECT 1 FROM bot_rekey b WHERE substr({table}.{column}, 1, instr({table}.{column}, '@') - 1) = '{prefix}' || b.new_id) AND EXISTS (SELECT 1 FROM bot_conversation_rekey m WHERE m.old_id = substr({table}.{column}, instr({table}.{column}, '@') + 1))");
        sqlx::query(&sql).execute(&mut *conn).await?;
    }
    // Runtime sources encode a routing key. Trace names are readable labels.
    sqlx::query(
        "UPDATE runtime_runs AS r SET source='agent:' || b.new_id FROM bot_rekey b
         WHERE r.source='agent:' || b.old_id AND julianday(r.created_at)>=julianday(b.created_at)",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE auto_pause AS p SET item_id=b.new_id FROM bot_rekey b
         WHERE p.item_kind='agent' AND p.item_id=b.old_id AND julianday(p.updated_at)>=julianday(b.created_at)"
    ).execute(&mut *conn).await?;

    // Exact-match columns, including current configuration and structured history.
    const BOT_REFS: &[(&str, &str)] = &[
        ("bots", "reports_to"),
        ("bot_telegram_connections", "agent_id"),
        ("channel_seats", "bot_id"),
        ("channel_messages", "bot_id"),
        ("channel_messages", "next_bot_id"),
        ("channel_message_turns", "bot_id"),
        ("channel_delivery_choices", "next_bot_id"),
        ("channel_memory_items", "written_by"),
        ("telegram_cards", "bot_id"),
        ("telegram_card_replies", "bot_id"),
        ("telegram_interactive_messages", "bot_id"),
        ("telegram_inbound_messages", "bot_id"),
        ("bot_personal_lessons", "bot_id"),
        ("bot_experience_processed", "bot_id"),
        ("bot_experience_failures", "bot_id"),
        ("bot_experience_queue", "bot_id"),
        ("bot_self_rules", "bot_id"),
        ("bot_tasks", "assigned_agent"),
        ("dream_team_nominations", "owner"),
        ("team_room_tasks", "reviewer"),
        ("context_handoffs", "recipient"),
        ("context_handoff_operations", "author"),
        ("context_handoff_snapshots", "recipient"),
        ("context_handoff_source_grants", "recipient_agent"),
        ("context_handoff_source_grants", "granted_by"),
        ("context_policy_turns", "bot_id"),
        ("context_channel_accounts", "recipient"),
        ("peer_assignment_receipts", "agent_id"),
    ];
    for &(table, column) in BOT_REFS {
        rekey_column(conn, table, column, "bot_rekey", None).await?;
    }
    // History without foreign keys can outlive a deleted and recreated slug.
    const HISTORICAL: &[(&str, &str, &str)] = &[
        ("sandbox_grants", "bot_id", "created_at"),
        ("egress_hosts", "bot_id", "first_at"),
        ("pinned_instructions", "scope_owner", "created_at"),
        ("pinned_instructions", "source_bot_id", "created_at"),
        ("bot_seat_notes", "bot_id", "created_at"),
        ("agent_loops", "agent_id", "created_at"),
        ("event_triggers", "target_bot_id", "created_at"),
        ("bot_task_notes", "author", "created_at"),
        ("bot_tasks", "created_by", "created_at"),
        ("space_local_jobs", "actor", "created_at"),
        ("team_room_posts", "author", "created_at"),
        ("team_room_members", "bot_id", "joined_at"),
        ("team_room_wakes", "bot_id", "created_at"),
        ("team_rooms", "lead", "created_at"),
        ("team_rooms", "requester", "created_at"),
        ("context_handoff_revisions", "author", "created_at"),
        ("telegram_scheduled_messages", "bot_id", "created_at"),
        ("agent_messages", "from_agent", "created_at"),
        ("agent_messages", "to_agent", "created_at"),
        ("trace_spans", "agent_id", "created_at"),
        ("tool_invocations", "agent_id", "created_at"),
        ("shell_reviews", "agent_id", "created_at"),
        ("bot_task_log", "bot_id", "created_at"),
        ("agent_loop_runs", "agent_id", "started_at"),
        ("space_results", "bot_id", "created_at"),
        ("run_checkpoints", "bot_id", "created_at"),
        ("dream_regression_cases", "bot_id", "created_at"),
        ("dream_tasks", "agent_id", "started_at"),
        ("dream_issues", "agent_id", "created_at"),
    ];
    for &(table, column, timestamp) in HISTORICAL {
        rekey_column(conn, table, column, "bot_rekey", Some(timestamp)).await?;
    }
    // Exposures have no timestamp. Use a dated task (even after trace
    // compaction) or a retained trace as evidence for this bot lifetime.
    sqlx::query(
        "CREATE TEMP TABLE exposure_owners(trace_id TEXT, bot_id TEXT, PRIMARY KEY(trace_id,bot_id))"
    ).execute(&mut *conn).await?;
    sqlx::query(
        "INSERT OR IGNORE INTO exposure_owners
         SELECT j.value,t.agent_id FROM dream_tasks t JOIN json_each(t.trace_ids) j
         JOIN bot_rekey b ON t.agent_id=b.new_id
         UNION ALL SELECT s.trace_id,s.agent_id FROM trace_spans s
         JOIN bot_rekey b ON s.agent_id=b.new_id WHERE s.trace_id IN (SELECT trace_id FROM dream_exposures)"
    ).execute(&mut *conn).await?;
    sqlx::query(
        "UPDATE dream_exposures AS e SET agent_id=b.new_id FROM bot_rekey b
         WHERE e.agent_id=b.old_id AND EXISTS (SELECT 1 FROM exposure_owners o
            WHERE o.trace_id=e.trace_id AND o.bot_id=b.new_id)",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query("DROP TABLE exposure_owners")
        .execute(&mut *conn)
        .await?;
    const CHAT_REFS: &[(&str, &str)] = &[
        ("messages", "conversation_id"),
        ("runtime_runs", "session_id"),
        ("runtime_runs", "conversation_id"),
        ("runtime_runs", "parent_session_id"),
        ("agent_messages", "root_chat_conversation_id"),
        ("conversation_epochs", "conversation_id"),
        ("conversation_epoch_history", "conversation_id"),
        ("usage_metrics", "conversation_id"),
        ("trace_spans", "conversation_id"),
        ("trace_message_links", "conversation_id"),
        ("tool_invocations", "conversation_id"),
        ("pinned_instructions", "conversation_id"),
        ("user_notifications", "conversation_id"),
        ("shell_inflight", "conversation_id"),
        ("trace_purpose_rollups", "conversation_id"),
        ("conversation_changes", "conversation_id"),
        ("conversation_feed_generations", "conversation_id"),
        ("guidance_measurements", "conversation_id"),
        ("channels", "conversation_id"),
        ("space_files", "conversation_id"),
        ("space_results", "conversation_id"),
        ("team_rooms", "root_chat_conversation_id"),
        ("context_hub_sources", "conversation_id"),
        ("peer_assignment_receipts", "conversation_id"),
        ("context_handoff_snapshots", "scope_chat"),
        ("context_handoff_source_grants", "target_conversation"),
        ("context_policy_turns", "conversation_id"),
        ("context_result_recoveries", "conversation_id"),
        ("heartbeat_goals", "chat_id"),
        ("file_read_state", "session_key"),
        ("space_local_jobs", "conversation"),
        ("agent_loops", "origin_chat_id"),
        ("conversations", "parent_id"),
        ("conversations", "id"),
    ];
    for &(table, column) in CHAT_REFS {
        rekey_column(conn, table, column, "bot_conversation_rekey", None).await?;
    }
    // Policy subjects are tagged: room and team identifiers must not be rewritten.
    sqlx::query("UPDATE context_policy_bindings SET subject_id = (SELECT new_id FROM bot_rekey WHERE old_id = subject_id) WHERE subject_kind = 'bot' AND subject_id IN (SELECT old_id FROM bot_rekey)")
        .execute(&mut *conn).await?;
    for table in ["context_handoffs", "context_policy_bindings"] {
        let sql = format!("UPDATE {table} SET scope_id = (SELECT new_id FROM bot_conversation_rekey WHERE old_id = scope_id) WHERE scope_kind = 'conversation' AND scope_id IN (SELECT old_id FROM bot_conversation_rekey)");
        sqlx::query(&sql).execute(&mut *conn).await?;
    }
    // Daily aggregates have no time of day; only whole days after creation are
    // unambiguously attributable to this bot lifetime.
    for table in ["trace_daily_aggregates", "trace_purpose_rollups"] {
        let sql = format!("UPDATE {table} SET agent_id = (SELECT new_id FROM bot_rekey m WHERE m.old_id = {table}.agent_id AND {table}.day > substr(m.created_at, 1, 10)) WHERE EXISTS (SELECT 1 FROM bot_rekey m WHERE m.old_id = {table}.agent_id AND {table}.day > substr(m.created_at, 1, 10))");
        sqlx::query(&sql).execute(&mut *conn).await?;
    }
    // Tagged scopes are not arbitrary prose and have a documented encoding.
    for &(table, column, prefix) in &[
        ("derived_records", "memory_scope", "bot:"),
        ("derived_records", "target", "agent:"),
        ("dream_sim_entries", "target_scope", "agent:"),
        ("dream_learning_agenda", "target_scope", "agent:"),
        ("dream_research_briefs", "target_scope", "agent:"),
    ] {
        let sql = format!("UPDATE {table} SET {column} = ?1 || (SELECT new_id FROM bot_rekey WHERE ?1 || old_id = {table}.{column}) WHERE EXISTS (SELECT 1 FROM bot_rekey WHERE ?1 || old_id = {table}.{column})");
        sqlx::query(&sql).bind(prefix).execute(&mut *conn).await?;
    }
    sqlx::query("DROP TABLE bot_conversation_rekey")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn rekey_column(
    conn: &mut SqliteConnection,
    table: &str,
    column: &str,
    mapping: &str,
    timestamp: Option<&str>,
) -> crate::Result<()> {
    let time = timestamp
        .map(|c| format!(" AND COALESCE(julianday({table}.{c}) >= julianday(m.created_at), 0)"))
        .unwrap_or_default();
    let sql = format!("UPDATE {table} SET {column} = (SELECT m.new_id FROM {mapping} m WHERE m.old_id = {table}.{column}{time}) WHERE EXISTS (SELECT 1 FROM {mapping} m WHERE m.old_id = {table}.{column}{time})");
    sqlx::query(&sql).execute(conn).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn migration_preserves_structured_links_and_prior_lifetimes() {
        let home = tempfile::tempdir().unwrap();
        let pool = super::super::init_pool(&home.path().join("legacy.db"))
            .await
            .unwrap();
        super::super::pre_identity_schema()
            .run(&pool)
            .await
            .unwrap();
        for sql in [
            "INSERT INTO bots (id,display_name,created_at,updated_at,reports_to) VALUES ('scout','Scout','2026-01-01','2026-01-01','main')",
            "INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES ('desktop-peer:scout','Scout','user','desktop_peer','2026-02-01','2026-02-01'), ('telegram-dm:scout:account:123','DM','user','telegram','2026-02-01','2026-02-01'), ('inbox-scout@desktop-peer:scout','Inbox','agent','agent','2026-02-01','2026-02-01')",
            "INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('m','desktop-peer:scout','user','scout stays in prose','2026-02-01')",
            "INSERT INTO bot_personal_lessons (bot_id,lesson,search_text,created_at) VALUES ('scout','learn','learn','2026-02-01')",
            "INSERT INTO bot_experience_processed (bot_id,request_id,processed_at,lesson) VALUES ('scout','r','2026-02-01','learn')",
            "INSERT INTO agent_messages (id,from_agent,to_agent,queue_key,content,created_at) VALUES ('current','operator','scout','scout@desktop-peer:scout','work','2026-02-01'), ('old','operator','scout','scout@desktop-peer:scout','old work','2025-01-01')",
            "INSERT INTO runtime_runs (id,kind,state,title,provider,model,source,conversation_id,created_at,updated_at) VALUES ('run','assistant','completed','work','p','m','agent:scout','inbox-scout@desktop-peer:scout','2026-02-01','2026-02-01')",
            "INSERT INTO trace_spans (span_id,trace_id,kind,name,status,conversation_id,created_at,started_at) VALUES ('span','trace','request','inbox: scout','ok','inbox-scout@desktop-peer:scout','2026-02-01','2026-02-01')",
            "INSERT INTO auto_pause(item_kind,item_id,updated_at) VALUES('agent','scout','2026-02-01')",
            "INSERT INTO conversations (id,title,kind,source,created_at,updated_at) VALUES ('scout','Task','agent','agent','2026-02-01','2026-02-01')",
            "INSERT INTO sandbox_grants(bot_id,kind,value,granted_by,created_at) VALUES('scout','host','old.example','operator','2025-01-01'),('scout','host','current.example','operator','2026-02-01')",
            r#"INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,trace_ids) VALUES ('td','scout','2026-02-01','2026-02-01','completed','["td1"]'), ('old','scout','2025-02-01','2025-02-01','completed','["old1"]')"#,
            "INSERT INTO dream_exposures VALUES('td1','scout','skill','demo','v1'),('old1','scout','skill','demo','v0')",
            "INSERT INTO bot_task_log (bot_id,task,outcome,created_at) VALUES ('scout','old','ok','2025-01-01'), ('scout','new','ok','2026-02-01')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        super::super::run_migrations(&pool).await.unwrap();
        let id: String = sqlx::query_scalar("SELECT id FROM bots WHERE display_name='Scout'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_ne!(id, "scout");
        let chat = format!("desktop-peer:{id}");
        let message: (String, String) =
            sqlx::query_as("SELECT conversation_id,content FROM messages WHERE id='m'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(message, (chat, "scout stays in prose".to_owned()));
        let dm: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE id=?")
            .bind(format!("telegram-dm:{id}:account:123"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(dm, 1);
        let lesson: (String, String) = sqlx::query_as(
            "SELECT bot_id,lesson FROM bot_experience_processed WHERE request_id='r'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(lesson, (id.clone(), "learn".to_owned()));
        let queue: (String, String) =
            sqlx::query_as("SELECT to_agent,queue_key FROM agent_messages WHERE id='current'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(queue, (id.clone(), format!("{id}@desktop-peer:{id}")));
        let old_queue: (String, String) =
            sqlx::query_as("SELECT to_agent,queue_key FROM agent_messages WHERE id='old'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            old_queue,
            ("scout".into(), "scout@desktop-peer:scout".into())
        );
        let inbox = format!("inbox-{id}@desktop-peer:{id}");
        let run: (String, String) =
            sqlx::query_as("SELECT source,conversation_id FROM runtime_runs WHERE id='run'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(run, (format!("agent:{id}"), inbox.clone()));
        let span: (String, String) =
            sqlx::query_as("SELECT name,conversation_id FROM trace_spans WHERE span_id='span'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(span, ("inbox: scout".into(), inbox));
        for query in [
            "SELECT id FROM conversations WHERE title='Task'",
            "SELECT item_id FROM auto_pause WHERE item_kind='agent'",
            "SELECT bot_id FROM sandbox_grants WHERE value='current.example'",
            "SELECT e.agent_id FROM dream_tasks t JOIN json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE t.task_id='td'",
        ] {
            assert_eq!(sqlx::query_scalar::<_,String>(query).fetch_one(&pool).await.unwrap(), id);
        }
        for query in [
            "SELECT bot_id FROM sandbox_grants WHERE value='old.example'",
            "SELECT agent_id FROM dream_exposures WHERE trace_id='old1'",
        ] {
            assert_eq!(
                sqlx::query_scalar::<_, String>(query)
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                "scout"
            );
        }
        let logs: Vec<(String, String)> =
            sqlx::query_as("SELECT task,bot_id FROM bot_task_log ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            logs,
            [
                ("old".to_owned(), "scout".to_owned()),
                ("new".to_owned(), id)
            ]
        );
        let violations: Vec<(String, i64, String, i64)> =
            sqlx::query_as("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(violations.is_empty(), "{violations:?}");
    }
}
