use super::*;

const EXPECTED_BASELINE_VERSION: i64 = 20261005151800;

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

// Persistence proof: upgrading an existing home indexes old messages, and the
// index follows committed writes, rollback and conversation deletion.
#[tokio::test]
async fn history_index_upgrade_and_writes_preserve_searchable_evidence() {
    let home = tempfile::tempdir().expect("temporary home");
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261006120000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('history-session','Agent session','agent','local','agent','2026-10-06T00:00:00Z','2026-10-06T00:00:00Z')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('old','history-session','assistant','người dùng mercury','2026-10-06T00:00:00Z')")
        .execute(&pool).await.unwrap();

    run_migrations(&pool).await.unwrap();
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
    let before: i64 = sqlx::query_scalar("SELECT total_changes()")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    sqlx::query("UPDATE messages SET content=content WHERE id='old'")
        .execute(&mut *connection)
        .await
        .unwrap();
    let after: i64 = sqlx::query_scalar("SELECT total_changes()")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(
        after - before,
        1,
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
async fn fresh_database_migrates_and_reopens_with_supported_task_states() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path).await.expect("open fresh db");
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('works', 'workflow_attempts', 'conversations')",
    )
    .fetch_all(&pool)
    .await
    .expect("list tables");
    assert_eq!(tables.len(), 3);
    let peer_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('peer_devices', 'peer_messages')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(peer_tables, 0);
    let applied_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("list applied migrations");
    assert_eq!(applied_versions.first(), Some(&EXPECTED_BASELINE_VERSION));

    sqlx::query(
        "INSERT INTO command_tasks (id, owner_id, project_id, conversation_id, run_id, admitted_by, \
           objective, mode, state, max_admissions, deadline_at, catalog_version, catalog_hash, created_at, updated_at) \
         VALUES ('task_1', 'owner', 'project', 'conversation', 'run_1', 'operator', 'work', 'reasoning', \
           'queued', 4, '2030-01-01T00:00:00Z', 1, 'hash', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .expect("insert a queued task");
    for state in [
        "queued",
        "running",
        "awaiting_agent",
        "verifying",
        "cancel_requested",
        "succeeded",
        "failed",
        "cancelled",
        "expired",
        "unknown",
    ] {
        sqlx::query("UPDATE command_tasks SET state = ? WHERE id = 'task_1'")
            .bind(state)
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{state} refused: {error}"));
    }
    assert!(sqlx::query(
        "UPDATE command_tasks SET state = 'awaiting_approval' WHERE id = 'task_1'"
    )
    .execute(&pool)
    .await
    .is_err());
    let state: String = sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = 'task_1'")
        .fetch_one(&pool)
        .await
        .expect("task state after rejected transition");
    assert_eq!(state, "unknown");
    pool.close().await;

    let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
    reopened.close().await;
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "a current database is never reset"
    );
}

#[tokio::test]
async fn untracked_legacy_database_is_backed_up_and_rebuilt() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    {
        let legacy = init_pool(&db_path).await.expect("legacy pool");
        sqlx::raw_sql(
            "CREATE TABLE legacy_notes (id TEXT PRIMARY KEY, body TEXT NOT NULL); \
             INSERT INTO legacy_notes VALUES ('note_1', 'preserve me');",
        )
        .execute(&legacy)
        .await
        .expect("seed untracked legacy schema");
        legacy.close().await;
    }

    let pool = open_and_migrate(&db_path)
        .await
        .expect("rebuild untracked legacy db");
    let legacy_table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'legacy_notes')",
    )
    .fetch_one(&pool)
    .await
    .expect("check rebuilt schema");
    assert!(!legacy_table_exists);
    pool.close().await;

    let backup = only_prebaseline_backup(home.path());
    let saved = SqlitePool::connect(&format!("sqlite://{}", backup.display()))
        .await
        .expect("open backup");
    let body: String = sqlx::query_scalar("SELECT body FROM legacy_notes WHERE id = 'note_1'")
        .fetch_one(&saved)
        .await
        .expect("legacy row kept in backup");
    assert_eq!(body, "preserve me");
}

#[tokio::test]
async fn database_before_the_baseline_is_backed_up_and_rebuilt() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let lock_path = home.path().join("data.db.workflow-dispatcher.lock");
    std::fs::write(&lock_path, "").expect("lock file");
    {
        let legacy = init_pool(&db_path).await.expect("legacy pool");
        sqlx::raw_sql(
            "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY); \
             INSERT INTO _sqlx_migrations VALUES (20261005143544), (20261005143723); \
             CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT); \
             INSERT INTO conversations VALUES ('main', 'Main');",
        )
        .execute(&legacy)
        .await
        .expect("seed older tracked schema");
        legacy.close().await;
    }

    let pool = open_and_migrate(&db_path).await.expect("rebuild old db");
    let conversations: Vec<String> = sqlx::query_scalar("SELECT id FROM conversations")
        .fetch_all(&pool)
        .await
        .expect("list conversations");
    assert_eq!(conversations, ["desktop"]);
    pool.close().await;
    assert!(
        lock_path.exists(),
        "dispatcher lock files are never removed"
    );

    let backup = only_prebaseline_backup(home.path());
    let saved = SqlitePool::connect(&format!("sqlite://{}", backup.display()))
        .await
        .expect("open backup");
    let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(&saved)
        .await
        .expect("count legacy versions");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'main'")
        .fetch_one(&saved)
        .await
        .expect("legacy row");
    assert_eq!((versions, title.as_str()), (2, "Main"));
}

#[tokio::test]
async fn unknown_newer_migration_fails_without_resetting_or_backing_up() {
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
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "future schemas are never reset"
    );
}

fn prebaseline_backups(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .expect("read database directory")
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().contains(".pre-baseline-"))
        .collect()
}

fn only_prebaseline_backup(directory: &Path) -> PathBuf {
    let backups = prebaseline_backups(directory);
    assert_eq!(backups.len(), 1, "expected exactly one pre-baseline backup");
    backups.into_iter().next().expect("backup exists")
}

// Legacy Project definitions and transcripts survive; inactive PM bindings are
// retired while a PM with a live run remains recoverable for another Project.
#[tokio::test]
async fn shared_project_sessions_upgrade_preserves_legacy_history() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")).unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261007090000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO projects(id,name,created_at,updated_at) VALUES ('legacy','Legacy','now','now'),('active','Active','now','now'),('next','Next','now','now');
        INSERT INTO project_pm(project_id,agent_id,state) VALUES ('legacy','pm-retired','ready'),('active','pm-active','ready');
        INSERT INTO project_team_members(project_id,agent_id,role) VALUES ('legacy','pm-retired','pm'),('active','pm-active','pm');
        INSERT INTO project_team_members(project_id,agent_id,role,manager_agent_id) VALUES ('legacy','specialist-retired','specialist','pm-retired'),('active','specialist-active','specialist','pm-active');
        INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at) VALUES ('pm-retired','Retired PM','agent','local','agent','2026-10-07T00:00:00Z','2026-10-07T00:00:00Z'),('pm-active','Active PM','agent','local','agent','2026-10-07T00:00:00Z','2026-10-07T00:00:00Z');
        INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES ('evidence','pm-retired','assistant','retained evidence','2026-10-07T00:00:00Z');
        INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,source,created_at,updated_at) VALUES ('active-run','agent','running','pm-active','Recover active PM','openai','test','project_pm','2026-10-07T00:00:00Z','2026-10-07T00:00:00Z');
        INSERT INTO runtime_run_projects(run_id,project_id,agent_id,origin_conversation_id) VALUES ('active-run','active','pm-active','pm-active');")
        .execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let assignments: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT project_id,agent_id,manager_agent_id FROM project_team_members ORDER BY project_id,agent_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        assignments,
        [
            ("active".into(), "pm-active".into(), None),
            (
                "active".into(),
                "specialist-active".into(),
                Some("pm-active".into())
            ),
            ("legacy".into(), "specialist-retired".into(), None),
        ]
    );
    let pm_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT project_id,agent_id FROM project_pm ORDER BY project_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(pm_rows, [("active".into(), "pm-active".into())]);
    sqlx::query("INSERT INTO project_pm(project_id,agent_id,session_id,state) VALUES ('next','pm-active','next-session','pending')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO project_team_members(project_id,agent_id,session_id,role) VALUES ('next','pm-active','next-session','pm')").execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM projects WHERE id='next'")
        .execute(&pool)
        .await
        .unwrap();
    let evidence: String =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id='pm-retired'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(evidence, "retained evidence");
    let members: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_team_members WHERE project_id='legacy'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(members, 1);
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn historical_session_migration_reopens_without_rewriting_checksums() {
    const VERSION: i64 = 20261007090000;
    const HISTORICAL_CHECKSUM: &str = "5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26";
    for (version, suffix, compatible) in [
        (VERSION, "\n", true),
        (VERSION, "\n\n", false),
        (VERSION, "\n-- unrelated edit\n", false),
        (20261005151801_i64, "\n", false),
    ] {
        let home = tempfile::tempdir().unwrap();
        let previous = tempfile::tempdir().unwrap();
        for entry in
            std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")).unwrap()
        {
            let source = entry.unwrap().path();
            let name = source.file_name().unwrap();
            let mut sql = std::fs::read_to_string(&source).unwrap();
            if name.to_string_lossy().starts_with(&version.to_string()) {
                sql.push_str(suffix);
            }
            std::fs::write(previous.path().join(name), sql).unwrap();
        }
        let db_path = home.path().join("data.db");
        let pool = init_pool(&db_path).await.unwrap();
        sqlx::migrate::Migrator::new(previous.path())
            .await
            .unwrap()
            .run(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('retained', 'Preserve existing data', 'desktop', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)")
            .execute(&pool).await.unwrap();
        let before: Vec<u8> =
            sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations WHERE version = ?")
                .bind(VERSION)
                .fetch_one(&pool)
                .await
                .unwrap();
        if compatible {
            assert_eq!(hex::encode(&before), HISTORICAL_CHECKSUM);
        }
        pool.close().await;
        let reopened = open_and_migrate(&db_path).await;
        let pool = if compatible {
            reopened.expect("historical trailing newline must remain readable")
        } else {
            assert!(
                matches!(reopened, Err(crate::AppError::Migrate(ref error)) if matches!(error.as_ref(), sqlx::migrate::MigrateError::VersionMismatch(refused_version) if *refused_version == version))
            );
            init_pool(&db_path).await.unwrap()
        };
        let title: String =
            sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'retained'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(title, "Preserve existing data");
        let after: Vec<u8> =
            sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations WHERE version = ?")
                .bind(VERSION)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(after, before, "opening must not rewrite migration history");
        pool.close().await;
    }
}

#[tokio::test]
async fn retired_peer_migration_history_requires_known_checksums_and_preserves_data() {
    const PEERS: [(i64, &str); 2] = [
        (
            20261103023608,
            "779af79ba9d211a1c9d50a95662c7d16ecc1cb09808515ab54aa7db26d9ecb9b0e495c5305d5db17814df51c02bdaf78",
        ),
        (
            20261103034229,
            "612fb663bd6209b7f682276bfd47c70cf90f754d818bc00e29f518be7334e413f2aa890e7eda7d716b91a002497a7ac9",
        ),
    ];
    const SESSION_VERSION: i64 = 20261007090000;
    const SESSION_CHECKSUM: &str = "5b7ebf23038922843de0a3f4ddf984cabb5bc24b3a54dba7e0e9ca90b28a8a58d6969a295b497a8e77dbbfc327190a26";

    for (versions, tampered, historical_session, pending) in [
        (&PEERS[..1], None, false, false),
        (&PEERS[1..], None, false, false),
        (&PEERS[..], None, false, false),
        (&PEERS[..], None, true, false),
        (&PEERS[..], Some(PEERS[0].0), false, false),
        (&PEERS[..], Some(PEERS[1].0), false, false),
        (&PEERS[..], Some(PEERS[1].0), false, true),
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("data.db");
        let pool = open_and_migrate(&path).await.unwrap();
        sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('retained', 'Preserved', 'desktop', 'created', 'updated')")
            .execute(&pool).await.unwrap();
        sqlx::raw_sql("CREATE TABLE peer_messages (content TEXT NOT NULL); INSERT INTO peer_messages (content) VALUES ('peer history');")
            .execute(&pool).await.unwrap();
        for (version, checksum) in versions {
            let mut checksum = hex::decode(checksum).unwrap();
            if tampered == Some(*version) {
                checksum[0] ^= 1;
            }
            sqlx::query("INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) VALUES (?, 'retired peer', CURRENT_TIMESTAMP, 1, ?, 0)")
                .bind(version).bind(checksum).execute(&pool).await.unwrap();
        }
        if historical_session {
            sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
                .bind(hex::decode(SESSION_CHECKSUM).unwrap())
                .bind(SESSION_VERSION)
                .execute(&pool)
                .await
                .unwrap();
        }
        if pending {
            sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 20261103025204")
                .execute(&pool)
                .await
                .unwrap();
        }
        let before: Vec<(i64, Vec<u8>)> =
            sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;

        let result = open_and_migrate(&path).await;
        let pool = if tampered.is_none() {
            result.expect("known retired migration checksums must reopen")
        } else {
            let error = result.expect_err("modified retired migration checksum must fail");
            assert!(
                matches!(error, crate::AppError::Migrate(ref error)
                    if matches!(error.as_ref(),
                        sqlx::migrate::MigrateError::VersionMismatch(version)
                        if Some(*version) == tampered)),
                "unexpected error for tampered version {tampered:?}: {error:?}"
            );
            init_pool(&path).await.unwrap()
        };
        let title: String =
            sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'retained'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(title, "Preserved");
        let peer_history: String = sqlx::query_scalar("SELECT content FROM peer_messages")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(peer_history, "peer history");
        let after: Vec<(i64, Vec<u8>)> =
            sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(after, before, "migration history must remain unchanged");
        pool.close().await;
        assert!(prebaseline_backups(home.path()).is_empty());
    }
}

// Upgrade proof for ADR 0036: open schemaVersion 2/3 Workflows and their
// schedules are closed, while terminal history and version 4 work are untouched.
#[tokio::test]
async fn retired_graph_upgrade_closes_open_v2_v3_work_and_schedules() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")).unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261019090000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    for (work, version, state, paused) in [
        ("v2-running", 2, "executing", None),
        (
            "v3-paused",
            3,
            "waiting_for_input",
            Some("2026-10-18T00:00:00.000Z"),
        ),
        ("v2-done", 2, "completed", None),
        ("v4-running", 4, "executing", None),
    ] {
        sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at,paused_at) VALUES (?,'owner',?,'request','objective','[]','{}','{}','2026-12-01T00:00:00.000Z',?,'running',3,1,?,'2026-10-18T00:00:00.000Z','2026-10-18T00:00:00.000Z',?)")
            .bind(work).bind(format!("cmd-{work}")).bind(state).bind(format!("rev-{work}")).bind(paused)
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,'owner',?,1,?,'digest','2026-10-18T00:00:00.000Z')")
            .bind(format!("rev-{work}")).bind(work).bind(format!(r#"{{"schemaVersion":{version},"objective":"objective"}}"#))
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO workflow_attempts (attempt_id,owner_id,work_id,revision_id,node_id,ordinal,status,input_json,started_at) VALUES (?,'owner',?,?,'node',1,'running','{}','2026-10-18T00:00:00.000Z')")
            .bind(format!("attempt-{work}")).bind(work).bind(format!("rev-{work}"))
            .execute(&pool).await.unwrap();
    }
    for (job, work) in [("job-v2", "v2-done"), ("job-v4", "v4-running")] {
        sqlx::query("INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,work_id,created_at,updated_at) VALUES (?,?,'','every','{}','workflow','{}',?,'2026-10-18T00:00:00Z','2026-10-18T00:00:00Z')")
            .bind(job).bind(job).bind(work)
            .execute(&pool).await.unwrap();
    }

    run_migrations(&pool).await.unwrap();

    let works: Vec<(String, String, String, i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT work_id,state,reason,work_version,event_cursor,paused_at FROM works ORDER BY work_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        works,
        [
            (
                "v2-done".into(),
                "completed".into(),
                "running".into(),
                3,
                1,
                None
            ),
            (
                "v2-running".into(),
                "failed".into(),
                "graph_schema_retired".into(),
                4,
                2,
                None
            ),
            (
                "v3-paused".into(),
                "failed".into(),
                "graph_schema_retired".into(),
                4,
                2,
                None
            ),
            (
                "v4-running".into(),
                "executing".into(),
                "running".into(),
                3,
                1,
                None
            ),
        ]
    );
    let attempts: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT work_id,status,error,completed_at IS NOT NULL FROM workflow_attempts ORDER BY work_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        attempts,
        [
            ("v2-done".into(), "running".into(), None, false),
            (
                "v2-running".into(),
                "failed".into(),
                Some("graph_schema_retired".into()),
                true
            ),
            (
                "v3-paused".into(),
                "failed".into(),
                Some("graph_schema_retired".into()),
                true
            ),
            ("v4-running".into(), "running".into(), None, false),
        ]
    );
    let events: Vec<(String, i64, String, String)> = sqlx::query_as(
        "SELECT work_id,cursor,event_type,payload_json FROM work_events ORDER BY work_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(events.len(), 2);
    for (work, cursor, event_type, payload) in events {
        assert_eq!((cursor, event_type.as_str()), (2, "workflow_state"));
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"state":"failed","reason":"graph_schema_retired","revisionId":format!("rev-{work}")})
        );
    }
    let jobs: Vec<(String, i64, Option<String>)> =
        sqlx::query_as("SELECT id,enabled,last_error FROM cron_jobs ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(jobs[0].0, "job-v2");
    assert_eq!(jobs[0].1, 0);
    assert!(jobs[0]
        .2
        .as_deref()
        .is_some_and(|error| error.starts_with("graph_schema_retired")));
    assert_eq!(jobs[1], ("job-v4".into(), 1, None));
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap()
        .is_empty());
}

// Upgrade proof for ADR 0007 (models only): an Experiment's active Variants become its models,
// each Trial keeps its Variant's model and Epoch, applies survive, and the removed tables go.
#[tokio::test]
async fn trials_compare_models_upgrade_keeps_trials_and_their_models() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")).unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261101093000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let variant = |id: &str, model: &str| {
        format!(
            "INSERT INTO variants (id,digest,spec_json,epoch_id,tokens_json,created_at) VALUES ('{id}','{id}','{{\"model\":{{\"profileId\":\"p\",\"model\":\"{model}\"}}}}','ep','{{}}','2026-10-01T00:00:00Z')"
        )
    };
    for statement in [
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at) VALUES ('ep','d','[]','[]','t','2026-10-01T00:00:00Z')".to_owned(),
        "INSERT INTO experiments (id,name,created_at) VALUES ('exp','Compare','2026-10-01T00:00:00Z')".to_owned(),
        variant("var_a", "alpha"),
        variant("var_b", "beta"),
        variant("var_c", "gamma"),
        "INSERT INTO experiment_variants (experiment_id,variant_id,name,added_at) VALUES ('exp','var_b','B','2026-10-01T00:00:01Z'), ('exp','var_a','A','2026-10-01T00:00:02Z')".to_owned(),
        "INSERT INTO experiment_variants (experiment_id,variant_id,name,added_at,archived_at) VALUES ('exp','var_c','C','2026-10-01T00:00:03Z','2026-10-02T00:00:00Z')".to_owned(),
        "INSERT INTO experiment_inputs (id,experiment_id,input,created_at) VALUES ('inp','exp','Do it','2026-10-01T00:00:00Z')".to_owned(),
        "INSERT INTO trials (id,experiment_id,input_id,variant_id,repeat_index,conversation_id,trace_id,status,cli_json,created_at) VALUES ('trial_a','exp','inp','var_a',0,'trial:trial_a','tr','completed','[]','2026-10-01T00:00:00Z')".to_owned(),
        "INSERT INTO trial_applies (id,experiment_id,trial_id,target_path,report_json,applied_at) VALUES ('apl','exp','trial_a','/tmp/p','{}','2026-10-01T00:00:00Z')".to_owned(),
        "INSERT INTO trial_verdicts (input_id,experiment_id,winner_trial_id,decided_at) VALUES ('inp','exp','trial_a','2026-10-01T00:00:00Z')".to_owned(),
    ] {
        sqlx::query(&statement).execute(&pool).await.unwrap();
    }

    run_migrations(&pool).await.unwrap();

    let models: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT position, profile_id, model FROM experiment_models WHERE experiment_id = 'exp' ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        models,
        [
            (0, "p".into(), "beta".into()),
            (1, "p".into(), "alpha".into())
        ]
    );
    let trial: (String, String, String, Option<String>) = sqlx::query_as(
        "SELECT profile_id, model, epoch_id, cli_json FROM trials WHERE id = 'trial_a'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        trial,
        ("p".into(), "alpha".into(), "ep".into(), Some("[]".into()))
    );
    let applies: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM trial_applies WHERE trial_id = 'trial_a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(applies, 1);
    let removed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('variants','experiment_variants','trial_verdicts','trial_judgements','variant_promotions')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(removed, 0);
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap()
        .is_empty());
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
async fn permission_policy_upgrade_preserves_queued_project_requests() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261102070000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,title,provider,model,created_at,updated_at) VALUES ('run','assistant','queued','title','provider','model','now','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_policy) VALUES ('message','main','agent','task','now','full_access')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES ('message','run')")
        .execute(&pool)
        .await
        .unwrap();
    run_migrations(&pool).await.unwrap();
    let policy: String = sqlx::query_scalar("SELECT m.permission_policy FROM agent_messages m JOIN project_requests q ON q.message_id=m.id WHERE q.run_id='run'").fetch_one(&pool).await.unwrap();
    assert_eq!(policy, "full_access");
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_policy) VALUES ('review','main','agent','task','now','auto_review')").execute(&pool).await.unwrap();
    assert!(sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_policy) VALUES ('bad','main','agent','task','now','invalid')").execute(&pool).await.is_err());
}
