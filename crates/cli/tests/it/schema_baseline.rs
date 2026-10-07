//! Fresh creation, reopen, pre-baseline backup and newer-schema refusal through
//! the recovery CLI. Evidence is written to `$CARGO_TARGET_TMPDIR/schema_baseline.json`.
//!
//! Failure modes: missing final columns or constraints, duplicate startup seeds,
//! reset on reopen or partial migration, lost legacy backup, or reset when the schema is too new.
use std::path::Path;

use rushdino_common::db;
use serde_json::json;

use super::support::{cli, write_home};

fn backups(home: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(home)
        .expect("read home")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.to_string_lossy().contains(".pre-baseline-"))
        .collect()
}

#[tokio::test]
async fn recovery_cli_creates_reopens_and_guards_the_schema_baseline() {
    let home = tempfile::tempdir().expect("home");
    let config = write_home(home.path(), 0, true, "schema-baseline-secret", None);
    let created = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(created.code, 0, "{}", created.stderr);
    assert_eq!(created.envelope()["via"], "database");

    let pool = db::init_pool(&config.db_path).await.expect("pool");
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("versions");
    assert_eq!(versions.len(), 23);
    assert_eq!(versions.first(), Some(&20261005151800));
    assert_eq!(versions.last(), Some(&20261006143602));
    let obsolete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN \
         ('command_approvals', 'sandbox_audit_log', 'idx_telegram_group_bindings_conversation')",
    )
    .fetch_one(&pool)
    .await
    .expect("obsolete objects");
    assert_eq!(obsolete, 0);
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('kept','Kept','t','t')",
    )
    .execute(&pool)
    .await
    .expect("project");
    pool.close().await;

    let reopened = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(reopened.code, 0, "{}", reopened.stderr);
    let pool = db::init_pool(&config.db_path).await.expect("reopen pool");
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE id='kept'")
        .fetch_one(&pool)
        .await
        .expect("kept project");
    assert_eq!(kept, 1);
    let seeds: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM conversations WHERE id='desktop'), \
         (SELECT COUNT(*) FROM telegram_runtime_status WHERE id=1)",
    )
    .fetch_one(&pool)
    .await
    .expect("startup seeds");
    assert_eq!(seeds, (1, 1));
    sqlx::query("INSERT INTO _sqlx_migrations (version,description,success,checksum,execution_time) VALUES (?,'future schema',1,X'00',0)")
        .bind(versions.last().expect("last version") + 1)
        .execute(&pool)
        .await
        .expect("future version");
    pool.close().await;

    let refused = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_ne!(refused.code, 0, "newer schema must be refused");
    assert!(backups(home.path()).is_empty(), "newer DB is never reset");
    let pool = db::init_pool(&config.db_path)
        .await
        .expect("preserved pool");
    let preserved: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE id='kept'")
        .fetch_one(&pool)
        .await
        .expect("preserved project");
    assert_eq!(preserved, 1);
    pool.close().await;

    let partial = tempfile::tempdir().expect("partial home");
    let config = write_home(partial.path(), 0, true, "partial-schema-secret", None);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let mut paths: Vec<_> = std::fs::read_dir(source)
        .expect("migration source")
        .map(|entry| entry.expect("migration").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect();
    paths.sort();
    let initial = tempfile::tempdir().expect("partial migrations");
    for path in paths.iter().take(2) {
        std::fs::copy(
            path,
            initial.path().join(path.file_name().expect("filename")),
        )
        .expect("copy initial migration");
    }
    let pool = db::init_pool(&config.db_path).await.expect("partial pool");
    sqlx::migrate::Migrator::new(initial.path())
        .await
        .expect("initial migrator")
        .run(&pool)
        .await
        .expect("initial tables");
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('partial','Partial','t','t')",
    )
    .execute(&pool)
    .await
    .expect("partial project");
    pool.close().await;
    let completed = cli(partial.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(completed.code, 0, "{}", completed.stderr);
    assert!(
        backups(partial.path()).is_empty(),
        "partial DB is never reset"
    );
    let pool = db::init_pool(&config.db_path)
        .await
        .expect("completed pool");
    let partial_result: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM projects WHERE id='partial'), \
         (SELECT COUNT(*) FROM _sqlx_migrations)",
    )
    .fetch_one(&pool)
    .await
    .expect("completed migrations");
    assert_eq!(partial_result, (1, 23));
    pool.close().await;

    let legacy = tempfile::tempdir().expect("legacy home");
    let config = write_home(legacy.path(), 0, true, "legacy-schema-secret", None);
    let pool = db::init_pool(&config.db_path).await.expect("legacy pool");
    sqlx::raw_sql(
        "CREATE TABLE _sqlx_migrations (version INTEGER PRIMARY KEY); \
         INSERT INTO _sqlx_migrations VALUES (20260925172557), (20261004065455); \
         CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT); \
         INSERT INTO conversations VALUES ('legacy', 'Legacy conversation');",
    )
    .execute(&pool)
    .await
    .expect("legacy schema");
    pool.close().await;
    let rebuilt = cli(legacy.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(rebuilt.code, 0, "{}", rebuilt.stderr);
    let saved = backups(legacy.path());
    assert_eq!(saved.len(), 1);
    let pool = db::init_pool(&saved[0]).await.expect("backup pool");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id='legacy'")
        .fetch_one(&pool)
        .await
        .expect("legacy data");
    assert_eq!(title, "Legacy conversation");
    pool.close().await;
    let pool = db::init_pool(&config.db_path).await.expect("rebuilt pool");
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM conversations")
        .fetch_all(&pool)
        .await
        .expect("fresh conversations");
    assert_eq!(titles, ["Desktop"]);
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("integrity");
    assert_eq!(integrity, "ok");
    pool.close().await;

    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("schema_baseline.json"),
        serde_json::to_string_pretty(&json!({
            "versions": versions,
            "created": created.envelope(),
            "reopened": reopened.envelope(),
            "startupSeeds": seeds,
            "futureSchema": {"exitCode": refused.code, "error": refused.stderr, "preservedProjects": preserved},
            "partialSchema": {"preservedProjects": partial_result.0, "migrationCount": partial_result.1},
            "legacyBackup": {"title": title, "freshConversations": titles},
            "integrity": integrity,
        }))
        .expect("serialize evidence"),
    )
    .expect("write evidence");
}
