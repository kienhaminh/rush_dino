use super::*;

#[tokio::test]
async fn cancelled_custom_begin_does_not_swallow_later_writes() {
    use sqlx::Connection;
    use std::{
        future::Future,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
    };

    struct Ready(tokio::sync::Notify);
    impl Wake for Ready {
        fn wake(self: Arc<Self>) {
            self.0.notify_one();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.notify_one();
        }
    }
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    let pool = init_pool(&path).await.unwrap();
    let observer = init_pool(&path).await.unwrap();
    let mut connection = pool.acquire().await.unwrap();
    // Force the later write to use this connection or its replacement.
    let mut held = Vec::new();
    for _ in 1..pool.options().get_max_connections() {
        held.push(pool.acquire().await.unwrap());
    }
    sqlx::query("CREATE TABLE cancellation_probe (status TEXT NOT NULL)")
        .execute(&mut *connection)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cancellation_probe VALUES ('running')")
        .execute(&mut *connection)
        .await
        .unwrap();
    let blocker = observer.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let ready = Arc::new(Ready(tokio::sync::Notify::new()));
    let waker = Waker::from(ready.clone());
    let mut cx = Context::from_waker(&waker);
    let mut begin = Box::pin(connection.begin_with("BEGIN IMMEDIATE"));
    // Acknowledge BEGIN, then cancel while custom-statement validation awaits its handle.
    assert!(matches!(begin.as_mut().poll(&mut cx), Poll::Pending));
    blocker.rollback().await.unwrap();
    ready.0.notified().await;
    assert!(matches!(begin.as_mut().poll(&mut cx), Poll::Pending));
    drop(begin);
    drop(connection);

    let mut later = pool.acquire().await.unwrap();
    sqlx::query("UPDATE cancellation_probe SET status = 'stopped'")
        .execute(&mut *later)
        .await
        .unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM cancellation_probe")
        .fetch_one(&observer)
        .await
        .unwrap();
    assert_eq!(
        status, "stopped",
        "a later write must be committed outside the cancelled transaction"
    );
}

#[tokio::test]
async fn history_index_writes_preserve_searchable_evidence() {
    let home = tempfile::tempdir().expect("temporary home");
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('history-session','Agent session','agent','local','agent','2026-10-06T00:00:00Z','2026-10-06T00:00:00Z')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('old','history-session','assistant','người dùng mercury','2026-10-06T00:00:00Z')")
        .execute(&pool).await.unwrap();

    let hits = |term: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT m.id FROM messages_fts JOIN messages m ON m.rowid=messages_fts.rowid WHERE messages_fts MATCH ? ORDER BY m.id")
                .bind(term).fetch_all(&pool).await.unwrap()
        }
    };
    assert_eq!(hits("nguoi").await, ["old"]);
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('new','history-session','assistant','mercury','2026-10-06T01:00:00Z')")
        .execute(&pool).await.unwrap();
    assert_eq!(hits("mercury").await, ["new", "old"]);
    let mut connection = pool.acquire().await.unwrap();
    let before: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT id, block FROM messages_fts_data ORDER BY id")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    sqlx::query("UPDATE messages SET content=content WHERE id='old'")
        .execute(&mut *connection)
        .await
        .unwrap();
    let after: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT id, block FROM messages_fts_data ORDER BY id")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert_eq!(
        after, before,
        "unchanged text must not rewrite the FTS index"
    );
    drop(connection);
    sqlx::query("UPDATE messages SET content='venus' WHERE id='old'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(hits("mercury").await, ["new"]);
    assert_eq!(hits("venus").await, ["old"]);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE messages SET content='jupiter' WHERE id='old'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(hits("venus").await, ["old"]);
    assert!(hits("jupiter").await.is_empty());
    sqlx::query("DELETE FROM messages WHERE id='new'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(hits("mercury").await.is_empty());
    sqlx::query("DELETE FROM conversations WHERE id='history-session'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(hits("venus").await.is_empty());
    sqlx::query("INSERT INTO messages_fts(messages_fts, rank) VALUES ('integrity-check', 1)")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn fresh_database_migrates_and_reopens() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path).await.expect("open fresh db");
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('runtime_runs', 'conversations')",
    )
    .fetch_all(&pool)
    .await
    .expect("list tables");
    assert_eq!(tables.len(), 2);
    let applied_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("list applied migrations");
    assert_eq!(
        applied_versions,
        vec![
            20270124000000,
            20270125000000,
            20270126000000,
            20270126000001,
            20270126000002,
            20270126000003,
            20270126000004,
            20270126000005,
            20270126000006,
            20270126000007,
            20270126000008,
            20270126000009,
            20270126000010,
            20270126000011,
            20270126000012,
            20270126000014,
            20270126000015,
            20270126000016,
            20270126000017,
            20270126000018,
            20270126000019,
            20270126000020,
            20270126000021,
            20270126000022,
            20270126000023,
            20270126000024,
            20270126000025,
            20270126000026,
            20270126000027,
            20270126000028,
            20270126000029,
        ]
    );

    let main = crate::bot_identity::main_id(&pool).await.unwrap();
    assert!(uuid::Uuid::try_parse(&main).is_ok());
    let profile = "SELECT system_prompt FROM bots WHERE is_main = 1";
    let instructions: String = sqlx::query_scalar(profile).fetch_one(&pool).await.unwrap();
    assert_eq!(
        instructions,
        crate::bot_identity::identity_markdown("Dino", crate::bot_identity::MAIN_INSTRUCTIONS)
    );
    let previous = crate::bot_identity::identity_markdown("Dino", PREVIOUS_DINO);
    let chief = crate::bot_identity::identity_markdown("Dino", ORIGINAL_CHIEF_OF_STAFF);
    let recent = crate::bot_identity::identity_markdown("Dino", PREVIOUS_CHIEF_OF_STAFF);
    for body in [
        format!("{recent}\nKeep this."),
        recent,
        format!("{chief}\nKeep this."),
        chief,
        previous.clone(),
        previous.replacen("## Personality\n\n", "", 1),
        format!("{previous}\nKeep this."),
    ] {
        sqlx::query("UPDATE bots SET system_prompt=? WHERE is_main=1")
            .bind(&body)
            .execute(&pool)
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        let updated: String = sqlx::query_scalar(profile).fetch_one(&pool).await.unwrap();
        assert_eq!(
            &updated,
            if body.ends_with("Keep this.") {
                &body
            } else {
                &instructions
            }
        );
    }
    sqlx::query("UPDATE bots SET system_prompt = 'Custom voice' WHERE is_main = 1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&pool)
        .await
        .unwrap()
        .is_none());
    pool.close().await;

    let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
    assert_eq!(crate::bot_identity::main_id(&reopened).await.unwrap(), main);
    let saved: String = sqlx::query_scalar(profile)
        .fetch_one(&reopened)
        .await
        .unwrap();
    assert_eq!(saved, "Custom voice");
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&reopened)
        .await
        .expect("integrity check");
    assert_eq!(integrity, "ok");
    reopened.close().await;
}

#[tokio::test]
async fn unsupported_databases_are_never_reset_or_imported() {
    for tracked in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("data.db");
        let pool = init_pool(&path).await.unwrap();
        sqlx::raw_sql("CREATE TABLE marker(value TEXT); INSERT INTO marker VALUES ('keep');")
            .execute(&pool)
            .await
            .unwrap();
        if tracked {
            sqlx::raw_sql("CREATE TABLE _sqlx_migrations(version BIGINT PRIMARY KEY); INSERT INTO _sqlx_migrations VALUES (20261215100800);")
                .execute(&pool).await.unwrap();
        }
        pool.close().await;
        assert!(open_and_migrate_with(&path, true).await.is_err());
        assert!(migrate_copy(&path).await.is_err());
        let pool = init_pool(&path).await.unwrap();
        let value: String = sqlx::query_scalar("SELECT value FROM marker")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(value, "keep");
        assert_eq!(migrations_tracked(&pool).await.unwrap(), tracked);
    }
}

#[tokio::test]
async fn unknown_newer_migration_preserves_database() {
    const FUTURE_VERSION: i64 = 99_999_999_999_999;
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path)
        .await
        .expect("create current database");
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('preserve', 'Keep this row', 'desktop', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .expect("seed durable data");
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) \
         VALUES (?, 'future schema', CURRENT_TIMESTAMP, 1, X'00', 0)",
    )
    .bind(FUTURE_VERSION)
    .execute(&pool)
    .await
    .expect("record a future migration version");
    pool.close().await;

    let error = open_and_migrate(&db_path)
        .await
        .expect_err("future migration versions must fail validation");
    assert!(
        error.to_string().to_lowercase().contains("migration"),
        "{error}"
    );

    let preserved = SqlitePool::connect(&format!("sqlite://{}", db_path.display()))
        .await
        .expect("reopen without migration runner");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'preserve'")
        .fetch_one(&preserved)
        .await
        .expect("original row remains");
    assert_eq!(title, "Keep this row");
    let version_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version = ?)")
            .bind(FUTURE_VERSION)
            .fetch_one(&preserved)
            .await
            .expect("future version remains");
    assert!(version_exists);
    preserved.close().await;
}

// A deferred transaction that reads, then writes after another connection
// committed, fails at once with "database is locked": busy_timeout does not
// cover a lock upgrade. BEGIN IMMEDIATE makes the other writer wait instead.
#[tokio::test]
async fn read_then_write_transactions_hold_the_write_lock_from_the_start() {
    let home = tempfile::tempdir().expect("temporary home");
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    sqlx::query("CREATE TABLE counter (n INTEGER)")
        .execute(&pool)
        .await
        .unwrap();
    let count = "SELECT COUNT(*) FROM counter";
    let insert = "INSERT INTO counter (n) VALUES (1)";

    let mut deferred = pool.begin().await.unwrap();
    let _: i64 = sqlx::query_scalar(count)
        .fetch_one(&mut *deferred)
        .await
        .unwrap();
    sqlx::query(insert).execute(&pool).await.unwrap();
    let upgrade = sqlx::query(insert).execute(&mut *deferred).await;
    assert!(
        upgrade
            .as_ref()
            .is_err_and(|error| error.to_string().contains("database is locked")),
        "{upgrade:?}"
    );
    deferred.rollback().await.unwrap();

    let mut immediate = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let _: i64 = sqlx::query_scalar(count)
        .fetch_one(&mut *immediate)
        .await
        .unwrap();
    let other = tokio::spawn({
        let pool = pool.clone();
        async move { sqlx::query(insert).execute(&pool).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    sqlx::query(insert).execute(&mut *immediate).await.unwrap();
    immediate.commit().await.unwrap();
    other.await.unwrap().unwrap();
    let rows: i64 = sqlx::query_scalar(count).fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 3);
}

#[tokio::test]
async fn performance_indexes_and_pragmas_are_applied() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path).await.unwrap();

    assert_eq!(pool.options().get_max_connections(), 12);
    let cache_size: i64 = sqlx::query_scalar("PRAGMA cache_size")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(cache_size, -32000);
    let mmap_size: i64 = sqlx::query_scalar("PRAGMA mmap_size")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(mmap_size, 134_217_728);
    let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(busy_timeout, 10_000);

    let redundant_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_observations_sequence')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !redundant_exists,
        "redundant idx_observations_sequence should be dropped"
    );

    let expected_indexes = [
        "idx_agent_messages_created_id",
        "idx_agent_messages_active_state",
        "idx_agent_messages_state_created",
        "idx_agent_messages_attention",
        "idx_agent_messages_reply_to",
        "idx_agent_messages_root_conv",
        "idx_agent_messages_from_to_created",
        "idx_runtime_runs_active",
        "idx_runtime_runs_updated",
        "idx_runtime_runs_completed",
        "idx_trace_spans_kind_started",
        "idx_trace_spans_roots_created",
        "idx_usage_metrics_created",
        "idx_messages_created",
        "idx_conversations_owner_kind_updated",
        "idx_conversations_created",
        "idx_derived_records_kind_status_target",
        "idx_dream_changes_status_gate",
        "idx_dream_changes_record",
        "idx_dream_regression_cases_record_created",
        "idx_agent_loop_runs_message",
        "idx_tool_logs_created",
        "idx_tool_invocations_created_status",
        "idx_channels_state_created",
        "idx_agent_loops_last_status_updated",
        "idx_observations_kind_created",
    ];
    for name in expected_indexes {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?)",
        )
        .bind(name)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(exists, "missing performance index {name}");
    }

    // Verify key queries plan via indexes rather than full table scans.
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN SELECT id FROM bot_messages WHERE state IN ('pending', 'processing') ORDER BY created_at DESC",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        plan.iter().any(|(_, _, _, detail)| {
            detail.contains("idx_agent_messages_active_state")
                || detail.contains("idx_agent_messages_state_created")
        }) && !plan
            .iter()
            .any(|(_, _, _, detail)| detail.contains("SCAN bot_messages")),
        "unexpected query plan: {plan:?}"
    );
}

#[tokio::test]
async fn pending_migrations_are_copied_aside_and_old_copies_pruned() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    let pool = open_and_migrate_with(&path, true).await.unwrap();
    // Up to date: nothing to copy.
    assert!(backup_before_pending_migrations(&pool, &path)
        .await
        .unwrap()
        .is_none());

    let backups_dir = migration_backups_dir(&path).unwrap();
    std::fs::create_dir_all(&backups_dir).unwrap();
    // Mix of a legacy root copy and copies inside backups/db/.
    std::fs::write(
        home.path().join("data.db.pre-migrate-20200101000000"),
        b"old",
    )
    .unwrap();
    for stamp in ["20200102000000", "20200103000000", "20200104000000"] {
        std::fs::write(
            backups_dir.join(format!("data.db.pre-migrate-{stamp}")),
            b"old",
        )
        .unwrap();
    }
    sqlx::query(
        "DELETE FROM _sqlx_migrations WHERE version = (SELECT MAX(version) FROM _sqlx_migrations)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let backup = backup_before_pending_migrations(&pool, &path)
        .await
        .unwrap()
        .expect("a pending migration takes a copy");
    assert_eq!(backup.parent(), Some(backups_dir.as_path()));

    let copy = init_pool(&backup).await.unwrap();
    let tables: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert!(tables > 0, "the copy holds the schema");

    assert!(
        home.path()
            .join("data.db.pre-migrate-20200101000000")
            .exists(),
        "legacy root copies are not managed backups"
    );
    let mut left: Vec<String> = std::fs::read_dir(&backups_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.starts_with("data.db.pre-migrate-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .collect();
    left.sort();
    assert_eq!(left.len(), 3, "{left:?}");
    assert_eq!(backup.file_name().unwrap().to_string_lossy(), left[2]);
}

#[tokio::test]
async fn desktop_peer_history_tracks_only_direct_exchanges() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_messages (id,from_agent,to_agent,content,created_at,kind,reply_to_message_id,root_chat_conversation_id) VALUES \
        ('old-request','operator','scout','old quartz','2026-01-01','request',NULL,NULL), \
        ('old-reply','scout','operator','old zircon','2026-01-02','deliverable','old-request',NULL), \
        ('handoff','scout','other','private handoff','2026-01-03','request',NULL,NULL), \
        ('wrong-peer','other','operator','wrong peer','2026-01-04','deliverable','old-request',NULL), \
        ('main-request','operator',(SELECT id FROM bots WHERE is_main=1),'main request','2026-01-05','request',NULL,NULL), \
        ('rooted','operator','scout','rooted request','2026-01-06','request',NULL,'some-root')")
        .execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_messages (id,from_agent,to_agent,content,created_at,kind,reply_to_message_id) VALUES \
        ('new-request','operator','scout','new topaz','2026-01-07','request',NULL), \
        ('new-reply','scout','operator','new opal','2026-01-08','deliverable','new-request'), \
        ('other-request','operator','other','other jade','2026-01-09','request',NULL)")
        .execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT conversation_id, role, content FROM messages WHERE conversation_id LIKE 'desktop-peer:%' ORDER BY created_at",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "desktop-peer:scout".into(),
                "user".into(),
                "old quartz".into()
            ),
            (
                "desktop-peer:scout".into(),
                "assistant".into(),
                "old zircon".into()
            ),
            (
                "desktop-peer:scout".into(),
                "user".into(),
                "new topaz".into()
            ),
            (
                "desktop-peer:scout".into(),
                "assistant".into(),
                "new opal".into()
            ),
            (
                "desktop-peer:other".into(),
                "user".into(),
                "other jade".into()
            ),
        ]
    );
    let hits: Vec<String> = sqlx::query_scalar("SELECT m.content FROM messages_fts JOIN messages m ON m.rowid=messages_fts.rowid WHERE messages_fts MATCH 'quartz OR opal' ORDER BY m.created_at")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(hits, ["old quartz", "new opal"]);
    let meta: (String, String, String) = sqlx::query_as(
        "SELECT kind, source, updated_at FROM conversations WHERE id='desktop-peer:scout'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        meta,
        ("user".into(), "desktop_peer".into(), "2026-01-08".into())
    );
}

#[tokio::test]
async fn legacy_bot_profiles_merge_duties_and_split_only_unambiguous_titles_once() {
    use sqlx::migrate::Migrate;

    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    let pool = init_pool(&path).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    conn.ensure_migrations_table().await.unwrap();
    conn.apply(MIGRATOR.iter().next().unwrap()).await.unwrap();
    drop(conn);
    let original =
        "## Approach\n\nUse sources.\n\n## Responsibilities\n\nCheck dates.\n\n## Voice\n\nBrief.";
    for (slug, name, title, body, rules) in [
        (
            "media",
            "Minh – Trưởng nhóm Media",
            None,
            "# Identity\n\nYou are Minh – Trưởng nhóm Media.\n\nSpeak plainly.",
            "Keep approvals.",
        ),
        ("social", "Vy - TikTok & Shorts", None, "", "Draft only."),
        (
            "dev",
            "Jean-Luc",
            Some("Full-stack"),
            original,
            "## Responsibilities\n\nReview drafts.",
        ),
        (
            "editor",
            "Mai · Editor",
            Some("Editor"),
            original,
            "Check dates.",
        ),
        (
            "a",
            "An — Analyst",
            None,
            "~~~md\n## Responsibilities\n~~~",
            "Check sources.",
        ),
        ("b", "An", None, "", ""),
        ("c", "Sam | Sales", Some("Designer"), "", ""),
        ("d", "Hà – Design", None, "", ""),
        ("e", "Hà – Growth", None, "", ""),
    ] {
        sqlx::query("INSERT INTO bots(id,slug,display_name,team_role,system_prompt,rules) VALUES(?,?,?,?,?,?)")
            .bind(uuid::Uuid::new_v4().to_string()).bind(slug).bind(name).bind(title)
            .bind(body).bind(rules).execute(&pool).await.unwrap();
    }
    let ids = "SELECT id,slug FROM bots ORDER BY slug";
    let original_ids: Vec<(String, String)> = sqlx::query_as(ids).fetch_all(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let read = "SELECT slug, display_name, team_role, system_prompt FROM bots ORDER BY slug";
    let rows: Vec<(String, String, Option<String>, String)> =
        sqlx::query_as(read).fetch_all(&pool).await.unwrap();
    let bot = |slug: &str| rows.iter().find(|r| r.0 == slug).unwrap();
    assert_eq!(bot("media").1, "Minh");
    assert_eq!(bot("media").2.as_deref(), Some("Trưởng nhóm Media"));
    assert_eq!(
        bot("media").3,
        "# Identity\n\nYou are Minh.\n\nSpeak plainly.\n\n## Responsibilities\n\nKeep approvals."
    );
    assert_eq!(bot("social").1, "Vy");
    assert!(bot("social")
        .3
        .ends_with("## Responsibilities\n\nDraft only."));
    assert_eq!(bot("dev").1, "Jean-Luc");
    assert_eq!(bot("dev").3.matches("## Responsibilities").count(), 1);
    assert!(bot("dev")
        .3
        .contains("Check dates.\n\nReview drafts.\n\n## Voice"));
    assert_eq!(bot("editor").3.matches("Check dates.").count(), 1);
    assert_eq!(bot("editor").1, "Mai");
    assert_eq!(bot("a").1, "An — Analyst");
    assert!(bot("a")
        .3
        .ends_with("~~~\n\n## Responsibilities\n\nCheck sources."));
    assert_eq!(bot("c").1, "Sam | Sales");
    assert_eq!(bot("d").1, "Hà – Design");
    assert_eq!(bot("e").1, "Hà – Growth");
    assert!(bot("main").3.contains("Coordinate with peer bots"));
    assert!(!bot("main").3.contains("Own the outcome across the team"));
    pool.close().await;
    let reopened = open_and_migrate(&path).await.unwrap();
    let after: Vec<(String, String, Option<String>, String)> =
        sqlx::query_as(read).fetch_all(&reopened).await.unwrap();
    assert_eq!(rows, after);
    assert_eq!(
        original_ids,
        sqlx::query_as::<_, (String, String)>(ids)
            .fetch_all(&reopened)
            .await
            .unwrap()
    );
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&reopened)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn notification_content_accepts_only_the_uncommented_dev_migration() {
    use sha2::{Digest, Sha384};
    let home = tempfile::tempdir().unwrap();
    let pool = open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let update = "UPDATE _sqlx_migrations SET checksum=? WHERE version=20270126000028";
    let dev = Sha384::digest(b"ALTER TABLE user_notifications ADD COLUMN rich_content TEXT;\n");
    sqlx::query(update)
        .bind(dev.to_vec())
        .execute(&pool)
        .await
        .unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query(update)
        .bind(vec![0_u8; 48])
        .execute(&pool)
        .await
        .unwrap();
    assert!(run_migrations(&pool).await.is_err());
}

#[tokio::test]
async fn artifact_view_accepts_only_the_uncommented_dev_migration() {
    let home = tempfile::tempdir().unwrap();
    let pool = open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let update = "UPDATE _sqlx_migrations SET checksum=? WHERE version=20270126000020";
    let dev = hex::decode("121a4c0e7ba077ca68f61e4392fd20cccba94449da11f3d84f72d35cfd1aa7440089fe745da927940e0ebe85abebba6d").unwrap();
    sqlx::query(update).bind(dev).execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query(update)
        .bind(vec![0_u8; 48])
        .execute(&pool)
        .await
        .unwrap();
    assert!(run_migrations(&pool).await.is_err());
}

async fn released_database(path: &Path) -> SqlitePool {
    use sqlx::migrate::Migrate;
    let pool = init_pool(path).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    conn.ensure_migrations_table().await.unwrap();
    sqlx::raw_sql(MIGRATOR.migrations[0].sql.as_ref())
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../tests/fixtures/board_0110.sql"))
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time)
        VALUES(20270121000000,'initial',1,X'3e00b3f1f5c091b88745c740c521fb3dde7596e387616ff9fa3c02141adafb108785665876cb5a9b3f6394b3967d10af',0)")
        .execute(&mut *conn).await.unwrap();
    sqlx::raw_sql("INSERT INTO bots(id,slug,display_name,rules) VALUES ('f128cad5-0110-4ab0-beef-df459facaa03','writer','An – Writer','Keep citations.');
        INSERT INTO bot_tasks(id,title,created_at,updated_at,status) VALUES ('old','Draft','a','b','needs_you');
        INSERT INTO bot_task_notes(id,task_id,author,body,created_at) VALUES ('note','old','system','Check quotes','c');")
        .execute(&mut *conn).await.unwrap();
    pool
}

#[tokio::test]
async fn release_upgrade_preserves_profiles_and_history_without_replaying_work() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    released_database(&path).await.close().await;
    let pool = open_and_migrate_with(&path, true).await.unwrap();
    assert!(backup_before_pending_migrations(&pool, &path)
        .await
        .unwrap()
        .is_none());
    pool.close().await;
    migrate_copy(&path).await.unwrap();
    let pool = open_and_migrate(&path).await.unwrap();
    // Homes already upgraded by 0.2 must still pass SQLx checksum validation.
    let checksum: Vec<u8> =
        sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations WHERE version=20270123000000")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(hex::encode(checksum), "c7269dbc4a98fc3e16bf445e2e8c16ad4634d29f4ab8ffbf48e6ac502deeba293ca1930d631d2862e1d6e4d361dc7030");
    let (name, role, body): (String, String, String) =
        sqlx::query_as("SELECT display_name,team_role,system_prompt FROM bots WHERE slug='writer'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((name.as_str(), role.as_str()), ("An", "Writer"));
    assert_eq!(body.matches("Keep citations.").count(), 1);
    for (query, expected) in [
        ("SELECT count(*) FROM tasks", 0),
        (
            "SELECT count(*) FROM board_history WHERE record->>'status'='needs_you'",
            1,
        ),
        (
            "SELECT count(*) FROM board_history WHERE record->>'body'='Check quotes'",
            1,
        ),
        ("SELECT count(*) FROM pragma_foreign_key_check", 0),
        (
            "SELECT count(*) FROM _sqlx_migrations WHERE version=20270121000000",
            1,
        ),
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(query)
                .fetch_one(&pool)
                .await
                .unwrap(),
            expected,
            "{query}"
        );
    }
    let fresh = open_and_migrate(&home.path().join("new.db")).await.unwrap();
    let schema =
        "SELECT type,name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name";
    let columns = "SELECT s.name, p.name FROM sqlite_schema s JOIN pragma_table_info(s.name) p
        WHERE s.type='table' AND s.name NOT LIKE 'sqlite_%' ORDER BY s.name,p.name";
    for schema in [schema, columns] {
        let objects = sqlx::query_as::<_, (String, String)>(schema)
            .fetch_all(&fresh)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_as::<_, (String, String)>(schema)
                .fetch_all(&pool)
                .await
                .unwrap(),
            objects
        );
    }
}

#[tokio::test]
async fn release_upgrade_rejects_unknown_checksum_and_rolls_back_late_failures() {
    for fault in [
        "UPDATE _sqlx_migrations SET checksum=X'00'",
        "DROP TRIGGER task_unarchive",
    ] {
        let home = tempfile::tempdir().unwrap();
        let pool = released_database(&home.path().join("data.db")).await;
        sqlx::query(fault).execute(&pool).await.unwrap();
        assert!(run_migrations(&pool).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT rules FROM bots WHERE slug='writer'")
                .fetch_one(&pool)
                .await
                .unwrap(),
            "Keep citations."
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM _sqlx_migrations")
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_tasks")
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM pragma_table_info('bots') WHERE name='team_role'"
            )
            .fetch_one(&pool)
            .await
            .unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn released_020_keeps_its_own_history() {
    use sqlx::migrate::Migrate;
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    conn.ensure_migrations_table().await.unwrap();
    for migration in MIGRATOR.iter().take_while(|m| m.version <= 20270126000026) {
        conn.apply(migration).await.unwrap();
    }
    drop(conn);
    run_migrations(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT min(version) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap(),
        20270124000000
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM board_history")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[test]
fn expiry_only_removes_managed_copies_of_the_current_database() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join("custom.db");
    let dir = migration_backups_dir(&db).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let protected = [
        "notes.txt",
        "other.db.pre-migrate-20260101000000",
        "custom.db.pre-migrate-20261301000000",
        "custom.db.pre-migrate-20260101000000.manual",
        "custom.db.pre-migrate-20260102000000",
        "custom.db.pre-migrate-20260102000000-wal",
        "custom.db.pre-migrate-20260103000000",
        "custom.db.pre-migrate-20260103000000-shm",
        "custom.db.pre-migrate-20260104000000",
        "custom.db.pre-migrate-20260104000000-journal",
    ];
    for name in protected {
        std::fs::write(dir.join(name), name).unwrap();
    }
    let managed = dir.join("custom.db.pre-migrate-20260101000000");
    std::fs::write(&managed, b"automatic").unwrap();
    let cutoff = SystemTime::now() + Duration::from_secs(60);
    assert_eq!(prune_migration_backups(&db, Some(cutoff)), 1);
    assert!(!managed.exists());
    for name in protected {
        assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), name);
    }
}

#[cfg(unix)]
#[test]
fn backup_pruning_never_follows_redirected_folders() {
    use std::os::unix::fs::symlink;

    for link in ["backups", "backups/db"] {
        let home = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let db = home.path().join("data.db");
        let link = home.path().join(link);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(external.path(), link).unwrap();
        let dir = migration_backups_dir(&db).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("data.db.pre-migrate-20260101000000");
        std::fs::write(&copy, b"manual").unwrap();
        let cutoff = SystemTime::now() + Duration::from_secs(60);
        assert_eq!(prune_migration_backups(&db, Some(cutoff)), 0);
        assert_eq!(std::fs::read(copy).unwrap(), b"manual");
    }
}
