use super::*;

const EXPECTED_BASELINE_VERSION: i64 = BASELINE_VERSION;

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
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy");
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
async fn upgrade_renames_the_legacy_general_session_source() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: LEGACY
            .iter()
            .take_while(|migration| migration.version < 20261121180000)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('general', 'Existing conversation', 'mobile', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let upgraded = open_and_migrate(&db_path).await.unwrap();
    let sources: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, source FROM conversations WHERE id IN ('desktop', 'general') ORDER BY id",
    )
    .fetch_all(&upgraded)
    .await
    .unwrap();
    let sources: Vec<_> = sources
        .iter()
        .map(|(id, source)| (id.as_str(), source.as_str()))
        .collect();
    assert_eq!(sources, [("desktop", "desktop"), ("general", "session")]);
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
    let peer_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('peer_devices', 'peer_messages')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(peer_tables, 0);
    let obsolete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN \
         ('command_approvals', 'sandbox_audit_log', 'library_pins', \
         'learning_reviews', 'learning_issue_occurrences', 'learning_lessons', 'idx_global_learning_issue_key', \
         'main_questions', 'idx_main_questions_scope', 'idx_main_questions_escalated', \
         'output_seen', 'telegram_bot_state', 'telegram_runtime_status', 'telegram_chat_bindings', \
         'telegram_updates', 'telegram_outbox', 'telegram_group_bindings', 'telegram_pairing_sessions', \
         'telegram_paired_users', 'telegram_connection_events', 'variants', 'experiment_variants', \
         'trial_verdicts', 'trial_judgements', 'variant_promotions')",
    )
    .fetch_one(&pool)
    .await
    .expect("obsolete objects");
    assert_eq!(obsolete, 0);
    let applied_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("list applied migrations");
    assert_eq!(applied_versions[0], EXPECTED_BASELINE_VERSION);
    assert_eq!(applied_versions.len(), MIGRATOR.iter().count());

    pool.close().await;

    let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&reopened)
        .await
        .expect("integrity check");
    assert_eq!(integrity, "ok");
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

// Historical Project metadata and evidence survive coordinator retirement;
// coordinator work and descendants cannot resume as global Main work.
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
            std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy"))
                .unwrap()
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
        let after: Vec<(i64, Vec<u8>)> =
            sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap();
        if compatible {
            assert_eq!(
                after.len(),
                MIGRATOR.iter().count(),
                "the legacy history is replaced by the baseline"
            );
            assert_eq!(after[0].0, BASELINE_VERSION);
        } else {
            let recorded = after
                .iter()
                .find(|(applied, _)| *applied == VERSION)
                .unwrap();
            assert_eq!(
                recorded.1, before,
                "a refused upgrade must not rewrite migration history"
            );
        }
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
        let pool = init_pool(&path).await.unwrap();
        LEGACY.run(&pool).await.unwrap();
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
        if tampered.is_none() {
            let versions: Vec<i64> = after.iter().map(|(version, _)| *version).collect();
            assert_eq!(
                versions,
                MIGRATOR
                    .iter()
                    .map(|migration| migration.version)
                    .collect::<Vec<_>>(),
                "the legacy history is replaced by the baseline"
            );
        } else {
            assert_eq!(
                after, before,
                "a refused upgrade must leave migration history unchanged"
            );
        }
        pool.close().await;
        assert!(prebaseline_backups(home.path()).is_empty());
    }
}

// Upgrade proof: a home with old Experiments, Variants and Trials migrates cleanly and ends
// with none of their tables (ADR 0102).
#[tokio::test]
async fn an_upgrade_with_old_trials_drops_the_experiment_tables() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy")).unwrap()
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

    let removed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('variants','experiment_variants','trial_verdicts','trial_judgements','variant_promotions','experiments','experiment_models','experiment_inputs','trials','trial_applies')",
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
async fn permission_policy_upgrade_preserves_queued_messages() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy");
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
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at) VALUES ('standard','main','agent','ordinary task','now')").execute(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let messages: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id,state,permission_policy FROM agent_messages ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        messages,
        [
            ("message".into(), "pending".into(), "full_access".into()),
            ("standard".into(), "pending".into(), "standard".into())
        ]
    );
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='run'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "queued");
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_policy) VALUES ('review','main','agent','task','now','auto_review')").execute(&pool).await.unwrap();
    assert!(sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_policy) VALUES ('bad','main','agent','task','now','invalid')").execute(&pool).await.is_err());
}

#[tokio::test]
async fn an_upgrade_with_projects_keeps_install_wide_data_and_drops_the_rest() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy")).unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261114120000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    for statement in [
        "INSERT INTO projects(id,name,created_at,updated_at) VALUES ('p1','Billing','now','now')",
        "INSERT INTO project_folders(id,project_id,path,name,created_at) VALUES ('f1','p1','/tmp/billing','billing','now')",
        "INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at,project_id) VALUES ('chat-p1','Billing chat','user','local','desktop','now','now','p1')",
        "INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES ('m-p1','chat-p1','user','project words','now'), ('m-main','desktop','user','main words','now')",
        "INSERT INTO dream_runs(id,scope,trigger,status,started_at) VALUES ('d-global','global','manual','completed','now'), ('d-p1','p1','manual','completed','now')",
        "INSERT INTO derived_records(id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) VALUES ('r-global','global','memory','s','a','global','positive','keeps','active','now','now'), ('r-p1','p1','memory','s','a','project:p1','positive','goes','active','now','now'), ('r-claim','global','memory','s','b','project:p1','positive','goes too','active','now','now')",
        "INSERT INTO dream_changes(id,dream_id,scope,operation,record_id,status,created_at) VALUES ('c-p1','d-p1','p1','add','r-p1','applied','now')",
        "INSERT INTO dream_checkpoints(scope,updated_at) VALUES ('p1','now')",
        "INSERT INTO observations(id,source_id,project_id,provenance,kind,content,created_at) VALUES ('o-global','s1',NULL,'user','correction','keeps','now'), ('o-p1','s2','p1','user','correction','goes','now')",
        "INSERT INTO observations(id,source_id,project_id,provenance,kind,content,evidence_json,created_at) VALUES ('o-raised','s3',NULL,'user','correction','goes too','{\"raisedFrom\":\"p1\"}','now')",
        "INSERT INTO claim_attributes(name,description,created_at) VALUES ('indentation','tabs','now')",
        "INSERT INTO pinned_instructions(id,project_id,text,attribute,created_at,updated_at) VALUES ('pin-global',NULL,'Use tabs.','indentation','now','now'), ('pin-p1','p1','Use spaces.','indentation','now','now')",
        "INSERT INTO trace_daily_aggregates(day,project_id,agent_id,model,kind,span_count,failure_count,failures_by_class_json,prompt_tokens,completion_tokens,cache_read_tokens,cache_write_tokens,cost_micro_usd,created_at) VALUES ('2026-10-01','','','m','llm_call',2,0,'{}',10,5,0,0,100,'now'), ('2026-10-01','p1','','m','llm_call',3,1,'{}',30,15,0,0,300,'now')",
    ] {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }

    run_migrations(&pool).await.unwrap();

    let remaining = |sql: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(sql)
                .fetch_all(&pool)
                .await
                .unwrap()
        }
    };
    let removed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('projects','project_folders','runtime_run_projects','command_tasks','command_artifacts','panel_states')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(removed, 0);
    let project_columns: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master m, pragma_table_info(m.name) c WHERE m.type='table' AND c.name='project_id'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(project_columns, 0, "a table still has a Project column");
    assert_eq!(
        remaining("SELECT id FROM conversations WHERE id IN ('desktop','chat-p1') ORDER BY id")
            .await,
        ["desktop"]
    );
    assert_eq!(
        remaining("SELECT id FROM messages ORDER BY id").await,
        ["m-main"]
    );
    assert_eq!(
        remaining("SELECT id FROM dream_runs ORDER BY id").await,
        ["d-global"]
    );
    assert_eq!(
        remaining("SELECT id FROM derived_records ORDER BY id").await,
        ["r-global"]
    );
    let checkpoint_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM dream_checkpoints")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(checkpoint_count, 1);
    let checkpoint_scope_cols: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('dream_checkpoints') WHERE name='scope'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(checkpoint_scope_cols, 0);
    assert_eq!(
        remaining("SELECT id FROM observations ORDER BY id").await,
        ["o-global"]
    );
    assert!(
        sqlx::query("DELETE FROM observations")
            .execute(&pool)
            .await
            .is_err(),
        "observations stay append-only"
    );
    assert_eq!(
        remaining("SELECT id FROM pinned_instructions").await,
        ["pin-global"]
    );
    let (spans, tokens): (i64, i64) =
        sqlx::query_as("SELECT SUM(span_count), SUM(prompt_tokens) FROM trace_daily_aggregates")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((spans, tokens), (5, 40), "rollups of every Project merge");
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn learning_removal_migration_drops_tables_and_unbinds_legacy_epochs() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_legacy")).unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261018090000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();

    for statement in [
        "INSERT INTO learning_reviews (id,project_id,created_at,analyzed_episodes,skipped_episodes,rejected_findings,corpus_hash,findings_json) VALUES ('rev-1',NULL,'now',1,0,0,'h','[]')",
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('iss-1',NULL,'learning_review','k1',1,'[]','now','now')",
        "INSERT INTO learning_issue_occurrences (issue_id,run_id,evidence_json,created_at) VALUES ('iss-1','run-1','[]','now')",
        "INSERT INTO learning_lessons (id,review_id,finding_id,target,instruction,created_at) VALUES ('les-1','rev-1','f1','tool_usage','skip','now')",
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) VALUES ('legacy-epoch','d1','{}','[{\"name\":\"researcher\",\"system_prompt\":\"Prompt\\n\\n## Approved learning guidance\\nApply relevant lessons within existing tool permissions\"}]','t','now','now')",
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) VALUES ('clean-epoch','d2','{}','[{\"name\":\"researcher\",\"system_prompt\":\"Prompt\"}]','t','now','now')",
        "INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) VALUES ('desktop','legacy-epoch','now','operator')",
        "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('clean','Clean','user','local','desktop','now','now')",
        "INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) VALUES ('clean','clean-epoch','now','operator')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }

    run_migrations(&pool).await.unwrap();

    let remaining_learning: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('learning_lessons','learning_issue_occurrences','learning_reviews','issues','idx_global_learning_issue_key')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining_learning, 0);

    let bindings: Vec<(String, String)> = sqlx::query_as(
        "SELECT conversation_id, epoch_id FROM conversation_epochs ORDER BY conversation_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(bindings, [("clean".to_owned(), "clean-epoch".to_owned())]);

    let historical_epoch: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM prompt_epochs WHERE id = 'legacy-epoch'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(historical_epoch, 1);
}

#[tokio::test]
async fn bot_managed_brain_upgrade_keeps_dreaming_rows_and_their_references() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: LEGACY
            .iter()
            .take_while(|migration| migration.version < 20261127090000)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&pool).await.unwrap();
    for statement in [
        "INSERT INTO dream_runs (id, scope, trigger, status, started_at) \
         VALUES ('dream', 'global', 'schedule', 'completed', 'now')",
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, \
         target, text, status, version, created_at, updated_at, issue) VALUES ('record', 'global', \
         'guidance', 'user', 'tone', 'global', 'positive', 'main', 'When asked, answer briefly.', \
         'active', 1, 'now', 'now', 'long replies')",
        "INSERT INTO derived_record_versions (record_id, version, text, qualifiers_json, \
         evidence_json, change_id, created_at) VALUES ('record', 1, 'When asked, answer briefly.', \
         '[]', '[]', 'change', 'now')",
        "INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, status, created_at, \
         gate) VALUES ('change', 'dream', 'global', 'add', 'record', 'applied', 'now', 'auto')",
        "INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, \
         created_at) VALUES ('case', 'record', 'change', 'episode', 1, 'model', 'now')",
        "INSERT INTO guidance_measurements (id, record_id, dream_id, conversation_id, \
         reply_message_id, request, opportunity, complied, harm, flagged, created_at) VALUES \
         ('measure', 'record', 'dream', 'desktop', 'reply', 'request', 1, 1, 0, 0, 'now')",
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, \
         text, status, created_at, updated_at) VALUES ('waited', 'global', 'memory', 'user', \
         'tone', 'global', 'positive', 'The user likes jokes.', 'proposed', 'now', 'now')",
        "INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, status, created_at, \
         gate) VALUES ('waiting', 'dream', 'global', 'add', 'waited', 'proposed', 'now', \
         'approval')",
        "INSERT INTO pinned_instructions (id, text, attribute, created_at, updated_at) VALUES \
         ('pin', 'Reply in Vietnamese.', 'response language', 'now', 'now')",
        // Pending edits of every kind: a merge and a split with the records they would write,
        // a rephrase that already carries a reason, and a return of a retired record.
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, \
         text, status, created_at, updated_at) VALUES \
         ('merged', 'global', 'memory', 'user', 'pets', 'global', 'positive', 'A dog, Rex.', 'proposed', 'now', 'now'), \
         ('part', 'global', 'memory', 'user', 'pets', 'global', 'positive', 'A dog.', 'proposed', 'now', 'now'), \
         ('gone', 'global', 'memory', 'user', 'city', 'global', 'positive', 'Lives in Lisbon.', 'retired', 'now', 'now')",
        "INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, inputs_json, \
         detail_json, text, reason, status, created_at, gate) VALUES \
         ('merge', 'dream', 'global', 'merge', 'merged', '[\"record\",\"waited\"]', '{}', NULL, NULL, 'proposed', 'now', 'approval'), \
         ('split', 'dream', 'global', 'split', 'part', '[\"record\"]', '{\"parts\":[\"part\"]}', NULL, NULL, 'proposed', 'now', 'approval'), \
         ('rephrase', 'dream', 'global', 'rephrase', 'record', '[]', '{}', 'Answer briefly.', 'clearer', 'proposed', 'now', 'approval'), \
         ('return', 'dream', 'global', 'return', 'gone', '[]', '{}', NULL, NULL, 'proposed', 'now', 'approval')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let upgraded = open_and_migrate(&db_path).await.unwrap();
    let violations: Vec<(String,)> =
        sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check")
            .fetch_all(&upgraded)
            .await
            .unwrap();
    assert!(violations.is_empty(), "{violations:?}");
    let kept: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM derived_records WHERE issue='long replies'), \
         (SELECT COUNT(*) FROM dream_changes WHERE record_id='record' AND gate='auto'), \
         (SELECT COUNT(*) FROM dream_regression_cases WHERE change_id='change'), \
         (SELECT COUNT(*) FROM guidance_measurements WHERE record_id='record')",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(kept, (1, 1, 1, 1));
    let original: Option<String> =
        sqlx::query_scalar("SELECT original_text FROM pinned_instructions WHERE id='pin'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
    assert_eq!(original.as_deref(), Some("Reply in Vietnamese."));
    let legacy: (String, String, String) = sqlx::query_as(
        "SELECT c.status, c.gate, r.status FROM dream_changes c JOIN derived_records r \
         ON r.id=c.record_id WHERE c.id='waiting'",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(
        (legacy.0.as_str(), legacy.1.as_str(), legacy.2.as_str()),
        ("dropped", "approval", "dropped"),
        "a change never approved is not applied"
    );
    let pending: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, status, reason FROM dream_changes \
         WHERE id IN ('merge','split','rephrase','return') ORDER BY id",
    )
    .fetch_all(&upgraded)
    .await
    .unwrap();
    for (id, status, reason) in &pending {
        assert_eq!(status, "dropped", "{id}");
        assert!(
            reason
                .as_deref()
                .is_some_and(|reason| reason.contains("never approved")),
            "{id}: {reason:?}"
        );
    }
    assert!(
        pending[1].2.as_deref().unwrap().starts_with("clearer; "),
        "{pending:?}"
    );
    let records: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, status, text FROM derived_records \
         WHERE id IN ('merged','part','gone','record') ORDER BY id",
    )
    .fetch_all(&upgraded)
    .await
    .unwrap();
    assert_eq!(
        records,
        [
            ("gone".into(), "retired".into(), "Lives in Lisbon.".into()),
            ("merged".into(), "dropped".into(), "A dog, Rex.".into()),
            ("part".into(), "dropped".into(), "A dog.".into()),
            (
                "record".into(),
                "active".into(),
                "When asked, answer briefly.".into()
            ),
        ],
        "pending edits leave their inputs as they were"
    );
    assert!(sqlx::query(
        "INSERT INTO dream_changes (id, dream_id, operation, status, created_at) \
         VALUES ('no-merge', 'dream', 'pin_merge', 'applied', 'now')",
    )
    .execute(&upgraded)
    .await
    .is_err());
    sqlx::query("UPDATE derived_records SET status='deleted' WHERE id='record'")
        .execute(&upgraded)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO dream_changes (id, dream_id, operation, pin_id, status, created_at) \
         VALUES ('pin-change', 'dream', 'pin_delete', 'pin', 'applied', 'now')",
    )
    .execute(&upgraded)
    .await
    .unwrap();
}

/// Every object in `pool`'s schema with whitespace-normalized SQL, apart from SQLx's own table.
async fn schema_of(pool: &SqlitePool) -> Vec<(String, String, String)> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT type, name, sql FROM sqlite_master \
         WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' \
         ORDER BY type, name",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(kind, name, sql)| {
            (
                kind,
                name,
                sql.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .collect()
}

// A v0.1.3 install (last migration 20261103042605_update_maintenance) keeps its data and ends
// on exactly the baseline schema, with no backup and no reset.
#[tokio::test]
async fn a_v0_1_3_database_upgrades_to_the_baseline_and_keeps_its_data() {
    const V0_1_3_LAST: i64 = 20261103042605;
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    let released = sqlx::migrate::Migrator {
        migrations: LEGACY
            .iter()
            .take_while(|migration| migration.version <= V0_1_3_LAST)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    released.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('kept', 'A conversation from v0.1.3', 'desktop', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES ('kept-message', 'kept', 'user', 'remember this', '2026-11-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let upgraded = open_and_migrate(&db_path)
        .await
        .expect("v0.1.3 database upgrades");
    let content: String =
        sqlx::query_scalar("SELECT content FROM messages WHERE id = 'kept-message'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
    assert_eq!(content, "remember this");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'kept'")
        .fetch_one(&upgraded)
        .await
        .unwrap();
    assert_eq!(title, "A conversation from v0.1.3");
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&upgraded)
            .await
            .unwrap();
    let expected: Vec<i64> = MIGRATOR.iter().map(|migration| migration.version).collect();
    assert_eq!(versions, expected, "only the baseline and what follows it");

    let fresh_home = tempfile::tempdir().unwrap();
    let fresh = open_and_migrate(&fresh_home.path().join("data.db"))
        .await
        .unwrap();
    assert_eq!(schema_of(&upgraded).await, schema_of(&fresh).await);
    upgraded.close().await;
    fresh.close().await;

    let reopened = open_and_migrate(&db_path)
        .await
        .expect("upgraded database reopens");
    reopened.close().await;
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "an upgrade is never a reset"
    );
}

// A development database that recorded `bot_seat_notes_self_source` under the baseline's version
// forgets that row, upgrades to the baseline, and keeps its seat notes.
#[tokio::test]
async fn seat_notes_recorded_at_the_baseline_version_still_upgrade() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    LEGACY.run(&pool).await.unwrap();
    let seat_notes = LEGACY_2026_11
        .iter()
        .find(|migration| migration.description.contains("bot seat notes self source"))
        .expect("the seat-notes migration follows the first baseline");
    sqlx::raw_sql(seat_notes.sql.as_ref())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) \
         VALUES (?, ?, CURRENT_TIMESTAMP, 1, ?, 0)",
    )
    .bind(FIRST_BASELINE_VERSION)
    .bind(seat_notes.description.as_ref())
    .bind(seat_notes.checksum.as_ref())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_seat_notes (bot_id, version, text, source, created_at) \
         VALUES ('main', 1, 'kept note', 'self', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let upgraded = open_and_migrate(&db_path)
        .await
        .expect("the database upgrades");
    let text: String = sqlx::query_scalar(
        "SELECT text FROM bot_seat_notes WHERE bot_id = (SELECT id FROM bots WHERE is_main = 1)",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(text, "kept note");
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&upgraded)
            .await
            .unwrap();
    let expected: Vec<i64> = MIGRATOR.iter().map(|migration| migration.version).collect();
    assert_eq!(versions, expected);
    let fresh_home = tempfile::tempdir().unwrap();
    let fresh = open_and_migrate(&fresh_home.path().join("data.db"))
        .await
        .unwrap();
    assert_eq!(schema_of(&upgraded).await, schema_of(&fresh).await);
    assert!(prebaseline_backups(home.path()).is_empty());
}

// v0.1.3 had one Telegram bot for Main. Its private chats and its pairing outlive the legacy drop
// of the Telegram tables: the chats as archived Telegram conversations, the pairing as Main's
// per-bot connection. Its group chats are removed with the old tables.
#[tokio::test]
async fn a_v0_1_3_telegram_setup_survives_the_upgrade() {
    const V0_1_3_LAST: i64 = 20261103042605;
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    let released = sqlx::migrate::Migrator {
        migrations: LEGACY
            .iter()
            .take_while(|migration| migration.version <= V0_1_3_LAST)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    released.run(&pool).await.unwrap();
    for statement in [
        "UPDATE telegram_runtime_status SET state = 'connected', bot_id = 42, \
         bot_username = 'dino_bot', token_fingerprint = 'current' WHERE id = 1",
        "INSERT INTO telegram_bot_state (bot_id, username, next_update_offset, updated_at) \
         VALUES (42, 'dino_bot', 901, 'now')",
        "INSERT INTO telegram_paired_users VALUES ('current', 42, 7, 'Older', 'older', '2026-11-01')",
        "INSERT INTO telegram_paired_users VALUES ('current', 42, 8, 'Operator', 'operator', '2026-11-02')",
        "INSERT INTO telegram_paired_users VALUES ('old-token', 42, 9, 'Stale', 'stale', '2026-11-03')",
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('tg-chat', 'Telegram chat', 'telegram', 'created', 'updated')",
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES ('tg-message', 'tg-chat', 'user', 'sent from Telegram', '2026-11-03T00:00:00Z')",
        "INSERT INTO telegram_chat_bindings VALUES (42, 8, 8, 'tg-chat', 'created')",
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('tg-group', 'Telegram group', 'telegram', 'created', 'updated')",
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES ('tg-group-message', 'tg-group', 'user', 'said in a group', '2026-11-03T00:00:00Z')",
        "INSERT INTO telegram_group_bindings (bot_id, chat_id, conversation_id, title, created_at) \
         VALUES (42, -100, 'tg-group', 'Team group', 'created')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let upgraded = open_and_migrate(&db_path)
        .await
        .expect("v0.1.3 database upgrades");
    let (source, archived): (String, Option<String>) =
        sqlx::query_as("SELECT source, archived_at FROM conversations WHERE id = 'tg-chat'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
    assert_eq!(source, "telegram");
    assert!(
        archived.is_some(),
        "an old Telegram chat is kept as history"
    );
    let content: String =
        sqlx::query_scalar("SELECT content FROM messages WHERE id = 'tg-message'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
    assert_eq!(content, "sent from Telegram");
    let group_left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM conversations WHERE id = 'tg-group') \
              + (SELECT COUNT(*) FROM messages WHERE conversation_id = 'tg-group')",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(group_left, 0, "old Telegram group chats are removed");

    let connection: (
        i64,
        Option<String>,
        Option<i64>,
        Option<String>,
        i64,
        String,
    ) = sqlx::query_as(
        "SELECT enabled, bot_username, allowed_chat_id, allowed_username, last_update_id, state \
         FROM bot_telegram_connections WHERE agent_id = (SELECT id FROM bots WHERE is_main = 1)",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(
        connection,
        (
            1,
            Some("dino_bot".to_owned()),
            Some(8),
            Some("operator".to_owned()),
            900,
            "connected".to_owned()
        )
    );

    let fresh_home = tempfile::tempdir().unwrap();
    let fresh = open_and_migrate(&fresh_home.path().join("data.db"))
        .await
        .unwrap();
    assert_eq!(schema_of(&upgraded).await, schema_of(&fresh).await);
    upgraded.close().await;
    fresh.close().await;
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "an upgrade is never a reset"
    );
}

#[tokio::test]
async fn dropping_dream_scope_preserves_rows_foreign_keys_and_fts() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    let pool = init_pool(&db_path).await.unwrap();
    let before_drop_scope = sqlx::migrate::Migrator {
        migrations: LEGACY_2026_11
            .iter()
            .take_while(|m| m.version < 20261202140000)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    before_drop_scope.run(&pool).await.unwrap();

    for statement in [
        "INSERT INTO dream_runs (id, scope, trigger, status, started_at) \
         VALUES ('dream-1', 'global', 'manual', 'completed', 'now')",
        "INSERT OR REPLACE INTO dream_checkpoints (scope, message_rowid, tool_rowid, observation_sequence, updated_at, measured_rowid) \
         VALUES ('global', 12, 3, 7, 'now', 9)",
        "INSERT INTO observations (id, source_id, provenance, kind, content, created_at) \
         VALUES ('obs-1', 'src-1', 'user', 'correction', 'skill:handoff test', 'now')",
        "INSERT INTO dream_skill_proposals (id, dream_id, scope, skill, base_hash, candidate, diff, rationale, evidence_json, through_sequence, status, created_at) \
         VALUES ('prop-1', 'dream-1', 'global', 'handoff', 'h0', 'c', 'd', 'r', '[]', 7, 'proposed', 'now')",
        "INSERT INTO dream_skill_checkpoints (scope, skill, through_sequence) \
         VALUES ('global', 'handoff', 7)",
        "INSERT INTO dream_skill_skipped_observations (scope, skill, observation_id, reason, created_at) \
         VALUES ('global', 'handoff', 'obs-1', 'too large', 'now')",
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, text, status, created_at, updated_at) \
         VALUES ('rec-1', 'global', 'memory', 'deploy', 'schedule', 'global', 'positive', 'Nightly builds deploy cleanly.', 'active', 'now', 'now')",
        "INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, status, created_at) \
         VALUES ('chg-1', 'dream-1', 'global', 'add', 'rec-1', 'applied', 'now')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let upgraded = open_and_migrate(&db_path).await.unwrap();
    let fk_violations: Vec<(String,)> =
        sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check")
            .fetch_all(&upgraded)
            .await
            .unwrap();
    assert!(fk_violations.is_empty(), "{fk_violations:?}");

    let remaining_scope_cols: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master m, pragma_table_info(m.name) c \
         WHERE m.type='table' AND c.name='scope' \
         AND m.name IN ('dream_runs','dream_checkpoints','dream_skill_proposals',\
         'dream_skill_checkpoints','dream_skill_skipped_observations','derived_records','dream_changes')",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(remaining_scope_cols, 0);

    let checkpoint: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT message_rowid, tool_rowid, observation_sequence, measured_rowid \
         FROM dream_checkpoints WHERE singleton=1",
    )
    .fetch_one(&upgraded)
    .await
    .unwrap();
    assert_eq!(checkpoint, (12, 3, 7, 9));

    let fts_hits: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM derived_records_fts f \
         JOIN derived_records r ON f.rowid = r.rowid \
         WHERE derived_records_fts MATCH 'deploy'",
    )
    .fetch_all(&upgraded)
    .await
    .unwrap();
    assert_eq!(fts_hits, ["rec-1"]);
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

/// A database on the first baseline's history, stopped after `last` (or at its end), with data.
async fn database_on_the_first_baseline_history(db_path: &Path, last: Option<i64>) {
    let pool = init_pool(db_path).await.unwrap();
    let history = sqlx::migrate::Migrator {
        migrations: LEGACY_2026_11
            .iter()
            .take_while(|migration| last.is_none_or(|last| migration.version <= last))
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    history.run(&pool).await.unwrap();
    for statement in [
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('kept', 'A conversation before the squash', 'desktop', 'created', 'updated')",
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES ('kept-message', 'kept', 'user', 'remember this', '2026-12-05T00:00:00Z')",
        "INSERT INTO bot_tasks (id, title, assigned_agent, created_at, updated_at) \
         VALUES ('kept-task', 'Ship the hierarchy', 'main', 'now', 'now')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;
}

async fn assert_upgraded_to_the_baseline_with_its_data(home: &Path, db_path: &Path) {
    let upgraded = open_and_migrate(db_path)
        .await
        .expect("a database on the first baseline's history upgrades");
    let content: String =
        sqlx::query_scalar("SELECT content FROM messages WHERE id = 'kept-message'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
    assert_eq!(content, "remember this");
    let task: String = sqlx::query_scalar("SELECT title FROM bot_tasks WHERE id = 'kept-task'")
        .fetch_one(&upgraded)
        .await
        .unwrap();
    assert_eq!(task, "Ship the hierarchy");
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&upgraded)
            .await
            .unwrap();
    let expected: Vec<i64> = MIGRATOR.iter().map(|migration| migration.version).collect();
    assert_eq!(versions, expected, "only the baseline and what follows it");

    let fresh_home = tempfile::tempdir().unwrap();
    let fresh = open_and_migrate(&fresh_home.path().join("data.db"))
        .await
        .unwrap();
    assert_eq!(schema_of(&upgraded).await, schema_of(&fresh).await);
    upgraded.close().await;
    fresh.close().await;

    let reopened = open_and_migrate(db_path)
        .await
        .expect("upgraded database reopens");
    reopened.close().await;
    assert!(
        prebaseline_backups(home).is_empty(),
        "an upgrade is never a reset"
    );
}

// A database at the end of the first baseline's history (the state of every development install
// before the 2026-12-05 squash) records the new baseline in its place and keeps its data.
#[tokio::test]
async fn a_database_at_the_end_of_the_first_baseline_history_keeps_its_data() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    database_on_the_first_baseline_history(&db_path, None).await;
    assert_upgraded_to_the_baseline_with_its_data(home.path(), &db_path).await;
}

// One partway through that history finishes it first.
#[tokio::test]
async fn a_database_partway_through_the_first_baseline_history_keeps_its_data() {
    let home = tempfile::tempdir().unwrap();
    let db_path = home.path().join("data.db");
    database_on_the_first_baseline_history(&db_path, Some(20261202000000)).await;
    assert_upgraded_to_the_baseline_with_its_data(home.path(), &db_path).await;
}

#[tokio::test]
async fn retired_space_skills_leave_bots_skill_lists() {
    let home = tempfile::tempdir().unwrap();
    let pool = open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    for (id, skills) in [
        ("build-lead", Some("build-workflow")),
        ("writer", Some("office-writer, cli-delegation")),
        ("mixed", Some("cli-delegation,design-workflow,avatar")),
        ("plain", Some("cli-delegation")),
        ("none", None),
    ] {
        sqlx::query("INSERT INTO bots (id, slug, skills) VALUES (?1, ?2, ?3)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(id)
            .bind(skills)
            .execute(&pool)
            .await
            .unwrap();
    }
    // The migration already ran on this fresh database; run it again over these bots.
    sqlx::raw_sql(include_str!(
        "../migrations/20261207040000_retired_space_skills.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let skills = |id: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>("SELECT skills FROM bots WHERE slug = ?1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(skills("build-lead").await, None);
    assert_eq!(skills("writer").await.as_deref(), Some("cli-delegation"));
    assert_eq!(
        skills("mixed").await.as_deref(),
        Some("cli-delegation,avatar")
    );
    assert_eq!(skills("plain").await.as_deref(), Some("cli-delegation"));
    assert_eq!(skills("none").await, None);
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

    for stamp in ["20200101000000", "20200102000000", "20200103000000"] {
        std::fs::write(
            home.path().join(format!("data.db.pre-migrate-{stamp}")),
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

    let copy = init_pool(&backup).await.unwrap();
    let tables: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert!(tables > 0, "the copy holds the schema");

    let mut left: Vec<String> = std::fs::read_dir(home.path())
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
    assert!(!left.contains(&"data.db.pre-migrate-20200101000000".to_owned()));
    assert_eq!(backup.file_name().unwrap().to_string_lossy(), left[2]);
}

#[tokio::test]
async fn desktop_peer_history_backfills_and_tracks_only_direct_exchanges() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version < 20261209000200)
            .cloned()
            .collect(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,kind,reply_to_message_id,root_chat_conversation_id) VALUES \
        ('old-request','operator','scout','old quartz','2026-01-01','request',NULL,NULL), \
        ('old-reply','scout','operator','old zircon','2026-01-02','deliverable','old-request',NULL), \
        ('handoff','scout','other','private handoff','2026-01-03','request',NULL,NULL), \
        ('wrong-peer','other','operator','wrong peer','2026-01-04','deliverable','old-request',NULL), \
        ('main-request','operator','main','main request','2026-01-05','request',NULL,NULL), \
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
async fn channel_tools_removal_preserves_history_and_current_channels() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version < 20261210120000)
            .cloned()
            .collect(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO channels (id, platform, external_chat_id, kind, conversation_id, notes, tools) VALUES \
        ('seated', 'telegram', '1', 'group', 'conv-1', 'keep', 'restricted'), \
        ('former', 'telegram', '2', 'group', 'conv-2', 'history', 'full'), \
        ('direct', 'telegram', '3', 'dm', 'conv-3', 'direct', 'full')")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('seated', 'main', 'lead')",
    )
    .execute(&pool)
    .await
    .unwrap();

    run_migrations(&pool).await.unwrap();
    let all: Vec<(String, String)> = sqlx::query_as("SELECT id, notes FROM channels ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        all,
        vec![
            ("direct".into(), "direct".into()),
            ("former".into(), "history".into()),
            ("seated".into(), "keep".into())
        ]
    );
    let current: Vec<String> = sqlx::query_scalar("SELECT id FROM current_channels ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(current, vec!["direct", "seated"]);
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('channels')")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!columns.iter().any(|name| name == "tools"));
}

#[tokio::test]
async fn channel_memory_upgrade_keeps_each_leads_summary_as_an_about_item() {
    let home = tempfile::tempdir().unwrap();
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version < 20261214100000)
            .cloned()
            .collect(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO channels (id, platform, external_chat_id, kind, conversation_id, headline, summary, summary_updated_at, updated_at) VALUES \
        ('kept', 'telegram', '1', 'group', 'conv-1', 'Chairs', '  Anna wants four chairs. ', '2026-12-01T10:00:00Z', '2026-12-02T10:00:00Z'), \
        ('blank', 'telegram', '2', 'group', 'conv-2', '', '   ', NULL, '2026-12-02T10:00:00Z')")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('kept', 'main', 'lead')",
    )
    .execute(&pool)
    .await
    .unwrap();

    run_migrations(&pool).await.unwrap();
    let items: Vec<(String, String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT channel_id, kind, text, written_by, updated_at FROM channel_memory_items",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        items,
        vec![(
            "kept".into(),
            "about".into(),
            "Anna wants four chairs.".into(),
            Some(main_id),
            "2026-12-01T10:00:00Z".into()
        )]
    );
    let headline: String = sqlx::query_scalar("SELECT headline FROM channels WHERE id = 'kept'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(headline, "Chairs");
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('channels')")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!columns.iter().any(|name| name.starts_with("summary")));
}
