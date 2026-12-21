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
    assert_eq!(applied_versions[0], 20261216000000);
    assert_eq!(applied_versions.len(), MIGRATOR.iter().count());

    let main = crate::bot_identity::main_id(&pool).await.unwrap();
    assert!(uuid::Uuid::try_parse(&main).is_ok());
    let profile = "SELECT system_prompt, rules FROM bots WHERE is_main = 1";
    let (personality, rules): (String, String) =
        sqlx::query_as(profile).fetch_one(&pool).await.unwrap();
    assert_eq!(personality, crate::bot_identity::MAIN_PERSONALITY.trim());
    assert_eq!(rules, crate::bot_identity::MAIN_RULES.trim());
    sqlx::query("UPDATE bots SET system_prompt = 'Custom voice', rules = NULL WHERE is_main = 1")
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
    let saved: (String, Option<String>) =
        sqlx::query_as(profile).fetch_one(&reopened).await.unwrap();
    assert_eq!(saved, ("Custom voice".to_owned(), None));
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
        "idx_bot_tasks_pos_updated",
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
        "EXPLAIN QUERY PLAN SELECT id FROM agent_messages WHERE state IN ('pending', 'processing') ORDER BY created_at DESC",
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
            .any(|(_, _, _, detail)| detail.contains("SCAN agent_messages")),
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
    for stamp in ["20200102000000", "20200103000000"] {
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
        !home
            .path()
            .join("data.db.pre-migrate-20200101000000")
            .exists(),
        "oldest legacy root copy must be pruned"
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
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,kind,reply_to_message_id,root_chat_conversation_id) VALUES \
        ('old-request','operator','scout','old quartz','2026-01-01','request',NULL,NULL), \
        ('old-reply','scout','operator','old zircon','2026-01-02','deliverable','old-request',NULL), \
        ('handoff','scout','other','private handoff','2026-01-03','request',NULL,NULL), \
        ('wrong-peer','other','operator','wrong peer','2026-01-04','deliverable','old-request',NULL), \
        ('main-request','operator',(SELECT id FROM bots WHERE is_main=1),'main request','2026-01-05','request',NULL,NULL), \
        ('rooted','operator','scout','rooted request','2026-01-06','request',NULL,'some-root')")
        .execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,kind,reply_to_message_id) VALUES \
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
async fn retiring_rooms_stops_only_legacy_work_and_preserves_history() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    for migration in MIGRATOR.iter().take_while(|m| m.version < 20261219000000) {
        sqlx::raw_sql(&migration.sql).execute(&pool).await.unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO team_rooms(id,title,lead,brief,phase,phase_started_at,created_at,updated_at)
            VALUES('r','project','lead','brief','work','t','t','t');
         INSERT INTO team_room_posts(id,room_id,seq,author,kind,body,created_at)
            VALUES('p','r',1,'lead','note','history','t');
         INSERT INTO bot_tasks(id,title,status,created_at,updated_at)
            VALUES('a','old','backlog','t','t'),('b','other','backlog','t','t'),('c','finished','done','t','t');
         INSERT INTO team_room_tasks(task_id,room_id,task_key,created_at)
            VALUES('a','r','a','t'),('c','r','c','t');
         INSERT INTO agent_messages(id,from_agent,to_agent,content,created_at)
            VALUES('wake','system:room','lead','start','t'),('dm','peer','lead','hello','t');
         INSERT INTO team_room_wakes(message_id,room_id,bot_id,purpose,created_at)
            VALUES('wake','r','lead','work','t');",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/20261219000000_retire_team_rooms.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let cards: Vec<String> = sqlx::query_scalar("SELECT status FROM bot_tasks ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(cards, ["blocked", "backlog", "done"]);
    let messages: Vec<String> = sqlx::query_scalar("SELECT state FROM agent_messages ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(messages, ["pending", "failed"]);
    let history: (String, String, String) = sqlx::query_as(
        "SELECT r.phase,w.state,p.body FROM team_rooms r
         JOIN team_room_wakes w ON w.room_id=r.id JOIN team_room_posts p ON p.room_id=r.id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        history,
        ("closed".into(), "skipped".into(), "history".into())
    );
}

#[tokio::test]
async fn task_status_upgrade_preserves_dependencies_and_operator_questions() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    for migration in MIGRATOR.iter().take_while(|m| m.version < 20261226000000) {
        sqlx::raw_sql(&migration.sql).execute(&pool).await.unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO bot_tasks(id,title,status,assigned_agent,created_at,updated_at) VALUES
         ('a','Open','backlog','dev','t','t'),('b','Peer','blocked','dev','t','t'),
         ('c','Operator','blocked','dev','t','t'),('d','Mention','review','dev','t','t'),
         ('e','Answered','review','dev','t','t'),('f','Done','done','dev','t','t');
         INSERT INTO task_waits(task_id,owner,waiting_for,reason,state,created_at) VALUES
         ('b','dev','qa','Check','waiting','t'),('c','dev','operator','Approve','overdue','t');
         INSERT INTO bot_task_notes(id,task_id,author,body,mentions_json,created_at) VALUES
         ('1','d','dev','@operator question','[\"operator\"]','t'),
         ('2','e','dev','@operator question','[\"operator\"]','t'),
         ('3','e','operator','Answer',NULL,'t');
         INSERT INTO bot_task_confirmations(task_id,review_token) VALUES('f','receipt');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let indexes = || {
        sqlx::query_scalar::<_, String>(
            "SELECT name FROM pragma_index_list('bot_tasks') ORDER BY name",
        )
        .fetch_all(&pool)
    };
    let before = indexes().await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/20261226000000_task_status.sql"))
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(indexes().await.unwrap(), before);
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap()
        .is_empty());
    let cards: Vec<String> = sqlx::query_scalar("SELECT status FROM bot_tasks ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        cards,
        [
            "todo",
            "in_progress",
            "needs_you",
            "needs_you",
            "in_progress",
            "completed"
        ]
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT review_token FROM bot_task_confirmations WHERE task_id='f'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        "receipt"
    );
    sqlx::query("INSERT INTO bot_task_notes(id,task_id,author,body,created_at) VALUES('4','c','operator','Yes','u')").execute(&pool).await.unwrap();
    let answered: (String,String,String) = sqlx::query_as("SELECT t.status,w.state,w.note_id FROM bot_tasks t JOIN task_waits w ON w.task_id=t.id WHERE t.id='c'").fetch_one(&pool).await.unwrap();
    assert_eq!(
        answered,
        ("in_progress".into(), "overdue".into(), "4".into())
    );
}

#[tokio::test]
async fn a_database_that_ran_the_misnumbered_cleanup_still_gets_the_context_graph() {
    use std::borrow::Cow;
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    // The bad build: migrations up to 20270102000000, then the cleanup under 20270103000000.
    let mut earlier: Vec<_> = MIGRATOR
        .iter()
        .filter(|migration| migration.version < 20270103000000)
        .cloned()
        .collect();
    let mut cleanup = MIGRATOR
        .iter()
        .find(|migration| migration.version == 20270104000000)
        .unwrap()
        .clone();
    cleanup.version = 20270103000000;
    earlier.push(cleanup);
    let bad = sqlx::migrate::Migrator {
        migrations: Cow::Owned(earlier),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    bad.run(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let graph: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='kg_nodes')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(graph, "context_graph ran under its own version");
    let applied: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT version, checksum FROM _sqlx_migrations WHERE version >= 20270103000000 ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let expected: Vec<(i64, Vec<u8>)> = MIGRATOR
        .iter()
        .filter(|migration| migration.version >= 20270103000000)
        .map(|migration| (migration.version, migration.checksum.to_vec()))
        .collect();
    assert_eq!(applied, expected);
    // A healthy database is left alone on the next start.
    run_migrations(&pool).await.unwrap();
}

#[tokio::test]
async fn misnumbered_context_graph_keeps_data_and_allows_event_conditions() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let mut earlier: Vec<_> = MIGRATOR
        .iter()
        .filter(|m| m.version < 20270101000000 || m.version == 20270103000000)
        .cloned()
        .collect();
    earlier.last_mut().unwrap().version = 20270101000000;
    sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(earlier),
        ..sqlx::migrate::Migrator::DEFAULT
    }
    .run(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO kg_nodes(id, kind, layer, summary, scope_kind, event_at, updated_at)
         VALUES ('saved', 'task', 'operational', 'existing', 'global', 't', 't')",
    )
    .execute(&pool)
    .await
    .unwrap();
    run_migrations(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    sqlx::query("SELECT wake_condition FROM event_triggers LIMIT 0")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT summary FROM kg_nodes WHERE id='saved'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "existing"
    );
}
