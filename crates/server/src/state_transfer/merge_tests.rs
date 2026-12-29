use std::path::Path;

use sqlx::SqlitePool;

use super::*;
use crate::state_transfer::export::open_copy;

async fn database(path: &Path, rows: &[&str]) {
    let pool = rushdino_common::db::open_and_migrate(path).await.unwrap();
    // DDL, the identity update and fixture inserts must use the same connection; SQLite's
    // prepared schema statements are connection-local.
    {
        let mut conn = pool.acquire().await.unwrap();
        let trigger: String = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='bot_identity_fixed'",
        )
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        sqlx::query("DROP TRIGGER bot_identity_fixed")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("UPDATE bots SET id='00000000-0000-4000-8000-000000000001' WHERE is_main=1")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query(&trigger).execute(&mut *conn).await.unwrap();
        for sql in rows {
            sqlx::query(sql)
                .execute(&mut *conn)
                .await
                .unwrap_or_else(|error| panic!("{sql}: {error}"));
        }
    }
    pool.close().await;
}

async fn schema() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    (dir, pool)
}

async fn merged_tables(pool: &SqlitePool) -> Vec<String> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    tables
        .into_iter()
        .filter(|table| {
            matches!(
                classify::class_of(table),
                Some(TableClass::Carry | TableClass::Trace)
            ) && !KEPT_AS_IS.contains(&table.as_str())
        })
        .collect()
}

#[tokio::test]
async fn every_table_numbering_its_own_rows_is_renumbered_or_kept_as_is() {
    let (_dir, pool) = schema().await;
    for table in merged_tables(&pool).await {
        let keys: Vec<(String, String)> = sqlx::query_as(&format!(
            "SELECT name, type FROM pragma_table_info('{table}') WHERE pk > 0"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        let numbered = keys.len() == 1 && keys[0].1.eq_ignore_ascii_case("INTEGER");
        let renumbered = RENUMBERED.iter().any(|(name, _)| *name == table);
        assert!(
            !numbered || renumbered,
            "`{table}` numbers its own rows: list it in merge.rs RENUMBERED (with the columns \
             that tell its rows apart) or KEPT_AS_IS"
        );
    }
    for (table, keys) in RENUMBERED {
        for key in *keys {
            let present: bool = sqlx::query_scalar(&format!(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = '{key}')"
            ))
            .fetch_one(&pool)
            .await
            .unwrap();
            assert!(present, "{table}.{key} is not in the schema");
        }
    }
    for table in KEPT_AS_IS {
        assert!(
            classify::class_of(table).is_some(),
            "{table} is not a table"
        );
    }
}

#[tokio::test]
async fn every_column_naming_a_matched_row_follows_the_match() {
    let (_dir, pool) = schema().await;
    // Column names that always name a row some match finds under another id.
    let named = |_table: &str, column: &str| -> Option<&'static str> {
        if column == "conversation_id" || column.ends_with("_conversation_id") {
            Some("conversation")
        } else if column == "space_id" {
            Some("space")
        } else if column == "record_id" {
            Some("record")
        } else if column == "channel_id" || column.ends_with("_channel_id") {
            Some("channel")
        } else {
            None
        }
    };
    for table in merged_tables(&pool).await {
        let columns: Vec<String> =
            sqlx::query_scalar(&format!("SELECT name FROM pragma_table_info('{table}')"))
                .fetch_all(&pool)
                .await
                .unwrap();
        for column in columns {
            let Some(name) = named(&table, &column) else {
                continue;
            };
            let found = MATCHES.iter().find(|found| found.name == name).unwrap();
            let own = found.table == table && found.id == column;
            assert!(
                own || found.refs.iter().any(|(t, c)| *t == table && *c == column),
                "{table}.{column} names a {name}: add it to that match's refs in merge.rs"
            );
        }
    }
    for found in MATCHES {
        for (table, column) in found.refs {
            let present: bool = sqlx::query_scalar(&format!(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = '{column}')"
            ))
            .fetch_one(&pool)
            .await
            .unwrap();
            assert!(present, "{table}.{column} is not in the schema");
        }
    }
}

const TARGET: &[&str] = &[
    "INSERT INTO bots (id, slug, display_name) VALUES ('11111111-1111-4111-8111-111111111111', 'writer', 'Writer here')",
    "INSERT INTO bot_service_identities (account_id, service_key, service_identity_id) VALUES \
     ('11111111-1111-4111-8111-111111111111', 'telegram', 'sid-here')",
    "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES \
     ('c-shared', 'Shared here', 'desktop', '2026-12-01', '2026-12-01'), \
     ('c-target', 'Only here', 'desktop', '2026-12-01', '2026-12-01'), \
     ('tg-target', 'Telegram', 'telegram_dm', '2026-12-01', '2026-12-01')",
    "INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES \
     ('m1', 'c-shared', 'user', 'first as kept here', '2026-12-01T01:00:00Z'), \
     ('mt', 'c-target', 'user', 'only here', '2026-12-01T01:00:00Z')",
    "INSERT INTO spaces (id, name, path, managed) VALUES ('t-space', 'Notes', '/x/notes', 1)",
    "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, text, \
     status, created_at, updated_at) VALUES ('r-target', 'memory', 'user', 'drink', 'user', \
     'positive', 'Likes tea', 'active', '2026-12-01', '2026-12-01')",
    "INSERT INTO derived_record_versions (record_id, version, text, qualifiers_json, \
     evidence_json, change_id, created_at) VALUES ('r-target', 1, 'Likes tea', '[]', '[]', \
     'chg-t', '2026-12-01')",
    "INSERT INTO channels (id, platform, external_chat_id, kind, conversation_id) VALUES \
     ('ch-target', 'telegram', '100', 'dm', 'tg-target')",
    "INSERT INTO bot_task_log (bot_id, task, outcome, created_at) VALUES \
     ('11111111-1111-4111-8111-111111111111', 'Draft', 'done', '2026-12-01')",
    "INSERT INTO observations (id, source_id, provenance, kind, content, created_at) VALUES \
     ('o-target', 'msg-9', 'user', 'feedback', 'Shorter, please', '2026-12-01')",
    "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES \
     ('d-target', 'schedule', 'running', '2026-12-01')",
    "INSERT OR REPLACE INTO dream_checkpoints (singleton, message_rowid, tool_rowid, observation_sequence, \
     updated_at, measured_rowid) VALUES (1, 2, 0, 1, '2026-12-01', 2)",
];

const SOURCE: &[&str] = &[
    "INSERT INTO bots (id, slug, display_name) VALUES \
     ('11111111-1111-4111-8111-111111111111', 'writer', 'Writer there'), ('22222222-2222-4222-8222-222222222222', 'scout', 'Scout')",
    "INSERT INTO bot_service_identities (account_id, service_key, service_identity_id) VALUES \
     ('11111111-1111-4111-8111-111111111111', 'github', 'sid-there'), ('22222222-2222-4222-8222-222222222222', 'github', 'sid-scout')",
    "INSERT INTO trace_bot_services (trace_id, account_id, service_key, service_identity_id) \
     VALUES ('t1', '11111111-1111-4111-8111-111111111111', 'github', 'sid-there')",
    "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES \
     ('c-shared', 'Shared there', 'desktop', '2026-12-01', '2026-12-01'), \
     ('c-source', 'Only there', 'desktop', '2026-12-02', '2026-12-02'), \
     ('tg-source', 'Telegram there', 'telegram_dm', '2026-12-02', '2026-12-02')",
    "INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES \
     ('m1', 'c-shared', 'user', 'first as it was there', '2026-12-01T01:00:00Z'), \
     ('m2', 'c-shared', 'assistant', 'a zebracorn answer', '2026-12-02T01:00:00Z'), \
     ('ms', 'c-source', 'user', 'only there', '2026-12-02T01:00:00Z'), \
     ('tm1', 'tg-source', 'user', 'hello from Telegram', '2026-12-02T01:00:00Z')",
    "INSERT INTO spaces (id, name, path, managed) VALUES ('s-space', 'Notes there', '/x/notes', 1)",
    "INSERT INTO group_chats (id, title, lead, space_id, created_at, updated_at) VALUES \
     ('notes-team', 'Notes team', '22222222-2222-4222-8222-222222222222', 's-space', '2026-12-02', '2026-12-02')",
    "INSERT INTO group_members (group_id, bot_id) VALUES ('notes-team', '22222222-2222-4222-8222-222222222222')",
    "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) VALUES \
     ('sf1', 's-space', 'a.md', 'c-source', 'm-1')",
    "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, text, \
     status, created_at, updated_at) VALUES \
     ('r-source', 'memory', 'user', 'drink', 'user', 'positive', 'Likes tea', 'active', \
     '2026-12-02', '2026-12-02'), \
     ('r-new', 'memory', 'user', 'city', 'user', 'positive', 'Lives in Hanoi', 'active', \
     '2026-12-02', '2026-12-02')",
    "INSERT INTO derived_record_versions (record_id, version, text, qualifiers_json, \
     evidence_json, change_id, created_at) VALUES \
     ('r-source', 1, 'Likes tea', '[]', '[]', 'chg-s', '2026-12-02'), \
     ('r-source', 2, 'Likes green tea', '[]', '[]', 'chg-s2', '2026-12-03')",
    "INSERT INTO channels (id, platform, external_chat_id, kind, conversation_id) VALUES \
     ('ch-source', 'telegram', '100', 'dm', 'tg-source')",
    "INSERT INTO channel_messages (id, channel_id, direction, text, state) VALUES \
     ('cm1', 'ch-source', 'in', 'hello from Telegram', 'received')",
    "INSERT INTO bot_task_log (bot_id, task, outcome, created_at) VALUES \
     ('11111111-1111-4111-8111-111111111111', 'Draft', 'done', '2026-12-01'), ('22222222-2222-4222-8222-222222222222', 'Look around', 'done', '2026-12-02')",
    "INSERT INTO observations (id, source_id, provenance, kind, content, created_at) VALUES \
     ('o-source', 'msg-9', 'user', 'feedback', 'Shorter, please', '2026-12-01'), \
     ('o-new', 'msg-10', 'user', 'feedback', 'Use tables', '2026-12-02')",
    // Its own Dream was running too: only one may, so the target's stays and this one's
    // change, which points at it, is left out.
    "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES \
     ('d-source', 'manual', 'running', '2026-12-02')",
    "INSERT INTO dream_changes (id, dream_id, operation, status, created_at) VALUES \
     ('dc1', 'd-source', 'add', 'applied', '2026-12-02')",
    "INSERT OR REPLACE INTO dream_checkpoints (singleton, message_rowid, tool_rowid, observation_sequence, \
     updated_at, measured_rowid) VALUES (1, 4, 0, 2, '2026-12-02', 4)",
];

async fn merge(target: &[&str], source: &[&str]) -> (tempfile::TempDir, SqlitePool, DatabaseMerge) {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let src = dir.path().join("src.db");
    database(&main, target).await;
    database(&src, source).await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ?1 AS src")
        .bind(src.to_string_lossy().into_owned())
        .execute(&mut conn)
        .await
        .unwrap();
    let merged = merge_database(&mut conn).await.unwrap();
    sqlx::query("DETACH DATABASE src")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::Connection::close(conn).await.unwrap();
    let pool = rushdino_common::db::open_and_migrate(&main).await.unwrap();
    (dir, pool, merged)
}

#[tokio::test]
async fn telegram_merge_preserves_receipts() {
    let (_dir, pool, _) = merge(&[], &[
        "INSERT INTO telegram_inbound_messages(bot_id,account_id,chat_id,thread_id,message_id)
         VALUES ('00000000-0000-4000-8000-000000000001','123',42,'','17')",
        "INSERT INTO telegram_interactive_messages(bot_id,account_id,chat_id,thread_id,message_id)
         VALUES ('00000000-0000-4000-8000-000000000001','123',42,'','18')",
    ]).await;
    assert_eq!(
        text(&pool, "SELECT message_id FROM telegram_inbound_messages").await,
        "17"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT message_id FROM telegram_interactive_messages"
        )
        .await,
        "18"
    );
}

async fn text(pool: &SqlitePool, sql: &str) -> String {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

async fn number(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

#[tokio::test]
async fn a_merge_adds_what_this_server_lacks_and_keeps_what_it_has() {
    let (_dir, pool, merged) = merge(TARGET, SOURCE).await;

    // The same ids: this server's rows stay as they are.
    assert_eq!(
        text(&pool, "SELECT display_name FROM bots WHERE slug = 'writer'").await,
        "Writer here"
    );
    assert_eq!(
        text(&pool, "SELECT content FROM messages WHERE id = 'm1'").await,
        "first as kept here"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT title FROM conversations WHERE id = 'c-shared'"
        )
        .await,
        "Shared here"
    );
    // A bot both have keeps this server's account; the source's services for it follow.
    assert_eq!(
        text(&pool, "SELECT id FROM bots WHERE slug = 'writer'").await,
        "11111111-1111-4111-8111-111111111111"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT group_concat(account_id || '/' || service_key, ' ') FROM \
             (SELECT * FROM bot_service_identities ORDER BY account_id, service_key)"
        )
        .await,
        "11111111-1111-4111-8111-111111111111/github 11111111-1111-4111-8111-111111111111/telegram 22222222-2222-4222-8222-222222222222/github"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT account_id FROM trace_bot_services WHERE trace_id = 't1'"
        )
        .await,
        "11111111-1111-4111-8111-111111111111"
    );
    // What it lacked came in, the shared chat with the source's later message.
    assert_eq!(
        text(&pool, "SELECT display_name FROM bots WHERE slug = 'scout'").await,
        "Scout"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT conversation_id FROM messages WHERE id = 'm2'"
        )
        .await,
        "c-shared"
    );
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM messages WHERE id IN ('ms', 'mt')"
        )
        .await,
        2
    );
    // Searchable like any message written here.
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'zebracorn'"
        )
        .await,
        1
    );

    // The same folder is one Space, this server's, with the source's file record.
    assert_eq!(number(&pool, "SELECT COUNT(*) FROM spaces").await, 1);
    assert_eq!(
        text(&pool, "SELECT space_id FROM space_files WHERE id = 'sf1'").await,
        "t-space"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT g.space_id FROM group_chats g JOIN group_members m ON m.group_id=g.id AND m.bot_id=g.lead WHERE g.id='notes-team'"
        )
        .await,
        "t-space"
    );
    // The same Telegram chat is this server's channel and conversation.
    assert_eq!(number(&pool, "SELECT COUNT(*) FROM channels").await, 1);
    assert_eq!(
        text(
            &pool,
            "SELECT channel_id FROM channel_messages WHERE id = 'cm1'"
        )
        .await,
        "ch-target"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT conversation_id FROM messages WHERE id = 'tm1'"
        )
        .await,
        "tg-target"
    );
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM conversations WHERE id = 'tg-source'"
        )
        .await,
        0
    );

    // Memory with the same text is this server's record; its versions stay this server's, a
    // later one the source had joins them. New Memory comes in.
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM derived_records WHERE id = 'r-source'"
        )
        .await,
        0
    );
    assert_eq!(
        text(
            &pool,
            "SELECT change_id FROM derived_record_versions \
             WHERE record_id = 'r-target' AND version = 1"
        )
        .await,
        "chg-t"
    );
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM derived_record_versions WHERE record_id = 'r-target'"
        )
        .await,
        2
    );
    assert_eq!(
        text(&pool, "SELECT text FROM derived_records WHERE id = 'r-new'").await,
        "Lives in Hanoi"
    );

    // Numbered rows get new numbers; one both had is not repeated.
    assert_eq!(number(&pool, "SELECT COUNT(*) FROM bot_task_log").await, 2);
    assert_eq!(number(&pool, "SELECT COUNT(*) FROM observations").await, 2);

    // A change of a Dream that could not come along is left out.
    assert_eq!(
        number(&pool, "SELECT COUNT(*) FROM dream_changes WHERE id = 'dc1'").await,
        0
    );
    assert_eq!(merged.dropped, 1);

    // This server's Dreaming had read everything: it goes on after the merged rows.
    let (messages, observations): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT MAX(rowid) FROM messages), (SELECT MAX(sequence) FROM observations)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let cursor: (i64, i64, i64) = sqlx::query_as(
        "SELECT message_rowid, measured_rowid, observation_sequence FROM dream_checkpoints",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cursor, (messages, messages, observations));

    assert_eq!(merged.added["bots"], 1);
    assert_eq!(merged.kept["bots"], 2, "Main and the writer");
    assert_eq!(merged.added["messages"], 3);
    assert_eq!(merged.kept["messages"], 1);
    assert_eq!(merged.added["memory"], 1);
    assert_eq!(merged.kept["memory"], 1);
    assert_eq!(merged.kept["spaces"], 1);
}

#[tokio::test]
async fn merging_a_copy_preserves_instruction_audiences_and_keeps_heartbeat_on() {
    let team = "INSERT INTO pinned_instructions (id, text, attribute, created_at, updated_at)
        VALUES ('team', 'Team wording', 'response tone', '2026-12-01', '2026-12-01')";
    let personal =
        "INSERT INTO pinned_instructions (id, text, attribute, scope_owner, created_at, updated_at)
        VALUES ('mine', 'Personal wording', 'response tone', 'writer', '2026-12-01', '2026-12-01')";
    let (_dir, pool, _) = merge(
        &[team],
        &["UPDATE heartbeat_settings SET enabled=0", personal],
    )
    .await;
    assert_eq!(
        number(&pool, "SELECT enabled FROM heartbeat_settings").await,
        1
    );
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM pinned_instructions WHERE attribute='response tone'"
        )
        .await,
        2
    );
}

#[tokio::test]
async fn merging_conflicting_personal_pins_keeps_both_sources_private() {
    let target_pin = "INSERT INTO pinned_instructions
        (id, text, attribute, scope_owner, operator_message_id, created_at, updated_at) VALUES
        ('target-pin','Current instruction','response tone','writer','target-msg','now','now')";
    let source_pin = "INSERT INTO pinned_instructions
        (id, text, attribute, scope_owner, operator_message_id, created_at, updated_at) VALUES
        ('other-pin','Another instruction','response tone','writer','source-msg','now','now')";
    let observations = "INSERT INTO observations
        (id,source_id,provenance,kind,content,evidence_json,created_at) VALUES
        ('private','obs1','user','feedback','Private text',json_object('userMessageId','inbox-user:source-msg'),'now'),
        ('other','obs2','user','feedback','Other feedback',json_object('userMessageId','other-msg'),'now')";
    let (_dir, pool, _) = merge(&[target_pin], &[source_pin, observations]).await;
    assert_eq!(text(&pool, "SELECT id FROM pinned_instructions WHERE scope_owner='writer' AND superseded_by IS NULL").await,"target-pin");
    assert_eq!(number(&pool, "SELECT count(*) FROM observations").await, 2);
    assert_eq!(
        text(&pool, "SELECT group_concat(id) FROM shareable_observations").await,
        "other"
    );
}

#[tokio::test]
async fn merging_dream_reviews_matches_signals_and_renumbers_pending_work() {
    let issue = |id: &str| {
        format!(
        "INSERT INTO dream_issues(id,agent_id,detector,signature,model,cohort,priority,status,
           tasks,occurrences,created_at,updated_at)
         VALUES('{id}','main','tool_failure','sig','m','c',1,'watching',1,1,'2026-12-01','2026-12-01')"
    )
    };
    let (_dir, pool, _) = merge(
        &[
            &issue("local"),
            "INSERT INTO dream_task_refresh(trace_id) VALUES('local-trace')",
        ],
        &[
            &issue("other"),
            "INSERT INTO dream_task_refresh(trace_id) VALUES('other-trace'),('local-trace')",
            "INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('run','schedule','completed','2026-12-01')",
            "INSERT INTO dream_reviews(issue_id,dream_id,verdict,created_at)
             VALUES('other','run','watching','2026-12-01')",
        ],
    ).await;
    assert_eq!(
        number(&pool, "SELECT count(*) FROM dream_task_refresh").await,
        2
    );
    assert_eq!(
        text(
            &pool,
            "SELECT issue_id FROM dream_reviews WHERE dream_id='run'"
        )
        .await,
        "local"
    );
}

#[tokio::test]
async fn dreaming_that_had_not_caught_up_reads_the_merged_rows_too() {
    let mut target = TARGET.to_vec();
    target.pop();
    target.push(
        "INSERT OR REPLACE INTO dream_checkpoints (singleton, message_rowid, tool_rowid, \
         observation_sequence, updated_at, measured_rowid) VALUES (1, 1, 0, 0, '2026-12-01', 1)",
    );
    let (_dir, pool, _) = merge(&target, SOURCE).await;
    let cursor: (i64, i64) =
        sqlx::query_as("SELECT message_rowid, observation_sequence FROM dream_checkpoints")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cursor, (1, 0));
}

#[test]
fn the_notes_name_what_came_in_and_what_stayed() {
    let mut database = DatabaseMerge::default();
    database.added.insert("bots".into(), 1);
    database.added.insert("messages".into(), 12_345);
    database.kept.insert("bots".into(), 2);
    database.other_added = 4;
    database.dropped = 1;
    let notes = notes(
        &database,
        super::super::merge_home::FilesMerge { added: 3, kept: 1 },
        &["agent.thinking_level".into()],
        &["profiles.openai".into()],
    );
    assert_eq!(
        notes,
        vec![
            "Added 1 bot, 12,345 messages and 4 other records.".to_owned(),
            "Kept this server's version of what both had (the same id or the same content): 2 \
             bots."
                .to_owned(),
            "Left out 1 record that pointed at something this server keeps in its own version."
                .to_owned(),
            "Added 3 files and kept this server's copy of 1 file both had.".to_owned(),
            "Filled in settings this server lacked: agent.thinking_level.".to_owned(),
            "Filled in secrets this server lacked: profiles.openai.".to_owned(),
        ]
    );
    assert_eq!(
        super::notes(
            &DatabaseMerge::default(),
            super::super::merge_home::FilesMerge::default(),
            &[],
            &[]
        ),
        vec!["Nothing new came in: this server already had all of it.".to_owned()]
    );
}

#[tokio::test]
async fn hub_merge_rejects_conflicting_frozen_session_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let src = dir.path().join("src.db");
    database(
        &main,
        &["INSERT INTO context_policy_turns VALUES ('event','bot','chat',NULL,'local evidence')"],
    )
    .await;
    database(
        &src,
        &["INSERT INTO context_policy_turns VALUES ('event','bot','chat',NULL,'other evidence')"],
    )
    .await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ?1 AS src")
        .bind(src.to_string_lossy().into_owned())
        .execute(&mut conn)
        .await
        .unwrap();
    let error = merge_database(&mut conn).await.unwrap_err().to_string();
    assert!(
        error.contains("conflicting Context Hub evidence"),
        "{error}"
    );
}

#[tokio::test]
async fn hub_scope_references_follow_matched_spaces_and_conversations() {
    let mut incoming = SOURCE.to_vec();
    incoming.extend([
        "INSERT INTO policy_revisions VALUES ('s-space','note.md','2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881','x')",
        "INSERT INTO context_policy_bindings VALUES ('policy','bot','writer','channel','ch-source','topic',0,'s-space','note.md','2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881','operator',NULL)",
    ]);
    let (_dir, pool, _) = merge(TARGET, &incoming).await;
    assert_eq!(
        text(
            &pool,
            "SELECT scope_id || ':' || space_id FROM context_policy_bindings WHERE id='policy'"
        )
        .await,
        "ch-target:t-space"
    );
}

#[tokio::test]
async fn merge_rejects_different_main_and_slug_lifetimes() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let source = dir.path().join("source.db");
    database(&main, &[]).await;
    database(&source, &[]).await;
    let pool = rushdino_common::db::open_and_migrate(&source)
        .await
        .unwrap();
    {
        let mut conn = pool.acquire().await.unwrap();
        let trigger: String = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='bot_identity_fixed'",
        )
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        sqlx::query("DROP TRIGGER bot_identity_fixed")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("UPDATE bots SET id='33333333-3333-4333-8333-333333333333' WHERE is_main=1")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query(&trigger).execute(&mut *conn).await.unwrap();
    }
    pool.close().await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ? AS src")
        .bind(source.to_string_lossy().as_ref())
        .execute(&mut conn)
        .await
        .unwrap();
    let error = merge_database(&mut conn).await.unwrap_err().to_string();
    assert!(error.contains("different Main bot identities"), "{error}");
    sqlx::query("DETACH DATABASE src")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::Connection::close(conn).await.unwrap();

    database(
        &main,
        &["INSERT INTO bots(id,slug) VALUES('11111111-1111-4111-8111-111111111111','writer')"],
    )
    .await;
    // The source is reset to the same Main but contains a different bot with the same slug.
    std::fs::remove_file(&source).unwrap();
    database(
        &source,
        &["INSERT INTO bots(id,slug) VALUES('22222222-2222-4222-8222-222222222222','WRITER')"],
    )
    .await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ? AS src")
        .bind(source.to_string_lossy().as_ref())
        .execute(&mut conn)
        .await
        .unwrap();
    let error = merge_database(&mut conn).await.unwrap_err().to_string();
    assert!(error.contains("conflicting bot slugs"), "{error}");
}

#[tokio::test]
async fn merge_rejects_divergent_service_identity_for_the_same_bot() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let source = dir.path().join("source.db");
    database(&main, &["INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES ('00000000-0000-4000-8000-000000000001','telegram','service-a')"]).await;
    database(&source, &["INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES ('00000000-0000-4000-8000-000000000001','telegram','service-b')"]).await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ? AS src")
        .bind(source.to_string_lossy().as_ref())
        .execute(&mut conn)
        .await
        .unwrap();
    let error = merge_database(&mut conn).await.unwrap_err().to_string();
    assert!(
        error.contains("conflicting bot service identities"),
        "{error}"
    );
}

#[tokio::test]
async fn merge_skips_empty_space_path_remaps_scopes_and_merges_colliding_space_file_chats() {
    let target = [
        "INSERT INTO spaces (id, name, path, managed) VALUES \
         ('t-empty', 'Empty T', '', 0), \
         ('t-space', 'Notes T', '/x/notes', 1)",
        "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES \
         ('c-file-t', 'File chat T', 'desktop', '2026-12-01', '2026-12-01')",
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) VALUES \
         ('sf-t', 't-space', 'shared.md', 'c-file-t', 'm-t')",
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, text, status, created_at, updated_at) VALUES \
         ('r-t', 'memory', 'proj', 'stack', 'project', 'space:t-space', 'positive', 'Uses Rust', 'active', '2026-12-01', '2026-12-01')",
        "INSERT INTO policy_revisions VALUES ('t-space', 'page.md', '8f6372a8b1509601faa57ff3a292cfcccb95aa2325c18b8e50b0c035ea1648fe', 'same body')",
    ];
    let source = [
        "INSERT INTO spaces (id, name, path, managed) VALUES \
         ('s-empty', 'Empty S', '', 0), \
         ('s-space', 'Notes S', '/x/notes', 1)",
        "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES \
         ('c-file-s', 'File chat S', 'desktop', '2026-12-02', '2026-12-02')",
        "INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES \
         ('m-file-s', 'c-file-s', 'user', 'merged into target file chat', '2026-12-02T01:00:00Z')",
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) VALUES \
         ('sf-s', 's-space', 'shared.md', 'c-file-s', 'm-s')",
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, text, status, created_at, updated_at) VALUES \
         ('r-s-dup', 'memory', 'proj', 'stack', 'project', 'space:s-space', 'positive', 'Uses Rust', 'active', '2026-12-02', '2026-12-02'), \
         ('r-s-new', 'memory', 'proj', 'lang', 'project', 'space:s-space', 'positive', 'Edition 2021', 'active', '2026-12-02', '2026-12-02')",
        "INSERT INTO context_sources (id, conversation_id, name, size, sha256, ready, updated_at) VALUES \
         ('src-okf', 'okf-resource:s-space', 'doc.pdf', 0, 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855', 1, 1)",
        "INSERT INTO policy_revisions VALUES ('s-space', 'page.md', '8f6372a8b1509601faa57ff3a292cfcccb95aa2325c18b8e50b0c035ea1648fe', 'same body'), \
         ('s-empty', 'orphan.md', '8f6372a8b1509601faa57ff3a292cfcccb95aa2325c18b8e50b0c035ea1648fe', 'same body')",
    ];
    let (_dir, pool, _) = merge(&target, &source).await;

    // Empty-path space is NOT matched to t-empty (and UNIQUE(spaces.path) keeps only target's row).
    assert_eq!(
        number(&pool, "SELECT COUNT(*) FROM spaces WHERE path = ''").await,
        1
    );
    assert_eq!(
        text(&pool, "SELECT id FROM spaces WHERE path = ''").await,
        "t-empty"
    );
    assert_eq!(
        number(&pool, "SELECT COUNT(*) FROM policy_revisions WHERE space_id = 't-empty' AND path = 'orphan.md'").await,
        0
    );
    // Project memory scope remaps and deduplicates.
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM derived_records WHERE id = 'r-s-dup'"
        )
        .await,
        0
    );
    assert_eq!(
        text(
            &pool,
            "SELECT memory_scope FROM derived_records WHERE id = 'r-s-new'"
        )
        .await,
        "space:t-space"
    );
    // okf-resource conversation_id remaps to target space.
    assert_eq!(
        text(
            &pool,
            "SELECT conversation_id FROM context_sources WHERE id = 'src-okf'"
        )
        .await,
        "okf-resource:t-space"
    );
    // Colliding space_files chat remaps messages onto target file chat without orphans.
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM conversations WHERE id = 'c-file-s'"
        )
        .await,
        0
    );
    assert_eq!(
        text(
            &pool,
            "SELECT conversation_id FROM messages WHERE id = 'm-file-s'"
        )
        .await,
        "c-file-t"
    );
}

#[tokio::test]
async fn hub_merge_rejects_conflicting_knowledge_revision_after_space_remap() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let src = dir.path().join("src.db");
    database(
        &main,
        &[
            "INSERT INTO spaces (id, name, path, managed) VALUES ('t-space', 'Notes', '/x/notes', 1)",
            "INSERT INTO policy_revisions VALUES ('t-space', 'page.md', 'rev1', 'local body')",
        ],
    )
    .await;
    database(
        &src,
        &[
            "INSERT INTO spaces (id, name, path, managed) VALUES ('s-space', 'Notes', '/x/notes', 1)",
            "INSERT INTO policy_revisions VALUES ('s-space', 'page.md', 'rev1', 'other body')",
        ],
    )
    .await;
    let mut conn = open_copy(&main).await.unwrap();
    sqlx::query("ATTACH DATABASE ?1 AS src")
        .bind(src.to_string_lossy().into_owned())
        .execute(&mut conn)
        .await
        .unwrap();
    let error = merge_database(&mut conn).await.unwrap_err().to_string();
    assert!(error.contains("policy_revisions"), "{error}");
}

#[tokio::test]
async fn channel_task_origin_and_admission_key_move_together() {
    let (_dir, pool) = schema().await;
    let mut conn = pool.acquire().await.unwrap();
    for (table, old, new) in [("channel", "a", "b"), ("channel_message", "m1", "m2")] {
        sqlx::query(&format!(
            "CREATE TEMP TABLE merge_{table} AS SELECT ? AS old, ? AS new"
        ))
        .bind(old)
        .bind(new)
        .execute(&mut *conn)
        .await
        .unwrap();
    }
    let expr = |col| mapped_expr("tasks", col, "s", &HashMap::new());
    let sql = format!(
        "SELECT {}, {} FROM (SELECT ? AS origin, ? AS source_key, ? AS parent_task_id) s",
        expr("origin"),
        expr("source_key")
    );
    for parent in [None, Some("parent")] {
        let (origin, key): (String, String) = sqlx::query_as(&sql)
            .bind(r#"{"channel":"channel","conversationId":"a","sourceMessageId":"m1","threadId":"7"}"#)
            .bind(if parent.is_some() {"child:parent:1"} else {r#"["root","channel","a","7","m1"]"#})
            .bind(parent).fetch_one(&mut *conn).await.unwrap();
        assert_eq!(
            origin,
            r#"{"channel":"channel","conversationId":"b","sourceMessageId":"m2","threadId":"7"}"#
        );
        assert_eq!(
            key,
            if parent.is_some() {
                "child:parent:1"
            } else {
                r#"["root","channel","b","7","m2"]"#
            }
        );
    }
}

#[tokio::test]
async fn merging_lessons_keeps_private_revisions_with_their_own_head() {
    let target = "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
        VALUES ('existing','bot:writer','writer','local','bot','now')";
    let source = "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
        VALUES ('existing','bot:other','other','private source','bot','now'),
               ('new','bot:other','other','initial','bot','now')";
    let revision = "UPDATE memory_lessons SET version=version+1,content='remote'";
    let run="INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('d','manual','completed','now')";
    let journal = "INSERT INTO dream_changes(id,dream_id,operation,status,created_at,detail_json)
        SELECT 'cleanup-'||id,'d','retire','applied','now',
               json_object('maintenance','lesson','lessonId',id,'version',version)
        FROM memory_lessons";
    let (_dir, pool, _) = merge(&[target], &[source, revision, run, journal]).await;
    assert_eq!(
        text(&pool, "SELECT group_concat(id) FROM dream_changes").await,
        "cleanup-new"
    );
    assert_eq!(
        text(
            &pool,
            "SELECT content FROM memory_lessons WHERE id='existing'"
        )
        .await,
        "local"
    );
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM memory_lesson_versions WHERE id='existing'"
        )
        .await,
        0
    );
    assert_eq!(
        text(
            &pool,
            "SELECT content FROM memory_lesson_versions WHERE id='new'"
        )
        .await,
        "initial"
    );
    sqlx::query("UPDATE memory_lessons SET content='renewed', version=2 WHERE id='existing'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        number(
            &pool,
            "SELECT COUNT(*) FROM memory_lessons_fts WHERE memory_lessons_fts MATCH 'renewed'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn board_history_preserves_distinct_records_with_the_same_local_row_number() {
    let shared = "INSERT INTO board_history VALUES ('bot_tasks',1,json_object('id','shared'))";
    let (_dir, pool, _) = merge(
        &[
            shared,
            "INSERT INTO board_history VALUES ('bot_tasks',2,json_object('id','left'))",
        ],
        &[
            shared,
            "INSERT INTO board_history VALUES ('bot_tasks',2,json_object('id','right'))",
        ],
    )
    .await;
    assert_eq!(number(&pool, "SELECT count(*) FROM board_history").await, 3);
    assert_eq!(number(&pool, "SELECT count(*) FROM tasks").await, 0);
}
