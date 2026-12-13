use std::path::Path;

use sqlx::migrate::{MigrateError, Migration, Migrator};

use super::*;
use crate::db::{init_pool, open_and_migrate};

const LESSON: &str = "Kiểm Tra Giả Định trước khi chọn cách làm.";

fn shipped() -> &'static Migration {
    MIGRATOR
        .iter()
        .find(|migration| migration.version == PERSONAL_LESSONS_VERSION)
        .unwrap()
}

fn replaced(sql: &str, from: &str, to: &str) -> String {
    assert_eq!(sql.matches(from).count(), 1, "{from:?}");
    sql.replacen(from, to, 1)
}

/// The drafts, oldest first, rebuilt from the shipped file by undoing each later edit.
fn drafts() -> [String; 4] {
    let shipped = shipped().sql.to_string();
    let linked = replaced(&shipped, "    search_text TEXT NOT NULL,\n", "");
    let failures = replaced(
        &replaced(&linked, "    lesson TEXT COLLATE NOCASE,\n", ""),
        "    PRIMARY KEY (bot_id, request_id),\n    FOREIGN KEY (bot_id, lesson) REFERENCES bot_personal_lessons(bot_id, lesson)\n",
        "    PRIMARY KEY (bot_id, request_id)\n",
    );
    let referenced = failures[..failures.find("-- Failed model calls").unwrap()].to_owned();
    let unreferenced = referenced.replace(" REFERENCES bots(id) ON DELETE CASCADE", "");
    assert_ne!(unreferenced, referenced);
    [unreferenced, referenced, failures, linked]
}

fn draft_migration(sql: &str) -> Migration {
    let shipped = shipped();
    Migration::new(
        shipped.version,
        shipped.description.clone(),
        shipped.migration_type,
        sql.to_owned().into(),
        shipped.no_tx,
    )
}

/// Runs the migrations before the personal-lessons one, then `draft` in its place.
async fn database_on_draft(db_path: &Path, draft: &str) -> SqlitePool {
    let mut migrations: Vec<Migration> = MIGRATOR
        .iter()
        .filter(|migration| migration.version < PERSONAL_LESSONS_VERSION)
        .cloned()
        .collect();
    migrations.push(draft_migration(draft));
    let pool = init_pool(db_path).await.unwrap();
    Migrator {
        migrations: migrations.into(),
        ignore_missing: MIGRATOR.ignore_missing,
        locking: MIGRATOR.locking,
        no_tx: MIGRATOR.no_tx,
    }
    .run(&pool)
    .await
    .unwrap();
    pool
}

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
            let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
            (kind, name, sql)
        })
        .collect()
}

async fn recorded_checksum(pool: &SqlitePool) -> Vec<u8> {
    sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations WHERE version = ?")
        .bind(PERSONAL_LESSONS_VERSION)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn refused(result: &Result<SqlitePool>) -> bool {
    matches!(result, Err(crate::AppError::Migrate(error))
        if matches!(error.as_ref(), MigrateError::VersionMismatch(version) if *version == PERSONAL_LESSONS_VERSION))
}

#[test]
fn the_known_drafts_are_the_rebuilt_ones() {
    let checksums: Vec<String> = drafts()
        .iter()
        .map(|draft| hex::encode(draft_migration(draft).checksum))
        .collect();
    assert_eq!(checksums, PERSONAL_LESSONS_DRAFTS);
    assert!(!checksums.contains(&hex::encode(&shipped().checksum)));
}

#[tokio::test]
async fn every_draft_reaches_the_shipped_schema_with_its_rows() {
    let fresh_home = tempfile::tempdir().unwrap();
    let fresh = open_and_migrate(&fresh_home.path().join("data.db"))
        .await
        .unwrap();
    let fresh_schema = schema_of(&fresh).await;
    fresh.close().await;

    for (index, draft) in drafts().iter().enumerate() {
        let linked = draft.contains("    lesson TEXT COLLATE NOCASE,");
        let failures = draft.contains("bot_experience_failures");
        let home = tempfile::tempdir().unwrap();
        let db_path = home.path().join("data.db");
        let pool = database_on_draft(&db_path, draft).await;
        assert_eq!(
            hex::encode(recorded_checksum(&pool).await),
            PERSONAL_LESSONS_DRAFTS[index]
        );
        sqlx::query("INSERT INTO bots (id) VALUES ('gone')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO bot_personal_lessons (bot_id, lesson, created_at) \
             VALUES ('main', ?1, '2026-12-10T07:39:00Z'), ('gone', 'A lesson of a removed bot.', 'now')",
        )
        .bind(LESSON)
        .execute(&pool)
        .await
        .unwrap();
        let processed = if linked {
            "INSERT INTO bot_experience_processed (bot_id, request_id, processed_at, lesson) \
             VALUES ('main', 'taught', 'then', ?1), ('main', 'empty', 'then', NULL), \
                    ('gone', 'removed', 'then', NULL)"
        } else {
            "INSERT INTO bot_experience_processed (bot_id, request_id, processed_at) \
             VALUES ('main', 'taught', 'then'), ('main', 'empty', 'then'), ('gone', 'removed', 'then')"
        };
        sqlx::query(processed)
            .bind(LESSON)
            .execute(&pool)
            .await
            .unwrap();
        if failures {
            sqlx::query(
                "INSERT INTO bot_experience_failures (bot_id, request_id, retry_after) \
                 VALUES ('main', 'retry', 'later'), ('gone', 'removed', 'later')",
            )
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query("DELETE FROM bots WHERE id = 'gone'")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;

        let upgraded = open_and_migrate(&db_path)
            .await
            .unwrap_or_else(|error| panic!("draft {index} must upgrade: {error}"));
        let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
            .fetch_one(&upgraded)
            .await
            .unwrap();
        let lessons: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT bot_id, lesson, search_text, created_at FROM bot_personal_lessons",
        )
        .fetch_all(&upgraded)
        .await
        .unwrap();
        assert_eq!(
            lessons,
            [(
                main_id.clone(),
                LESSON.to_owned(),
                LESSON.to_lowercase(),
                "2026-12-10T07:39:00Z".to_owned()
            )],
            "draft {index}"
        );
        let processed: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT bot_id, request_id, lesson FROM bot_experience_processed ORDER BY request_id",
        )
        .fetch_all(&upgraded)
        .await
        .unwrap();
        let taught = linked.then(|| LESSON.to_owned());
        assert_eq!(
            processed,
            [
                (main_id.clone(), "empty".to_owned(), None),
                (main_id, "taught".to_owned(), taught),
            ],
            "draft {index}"
        );
        let retried: Vec<String> =
            sqlx::query_scalar("SELECT request_id FROM bot_experience_failures")
                .fetch_all(&upgraded)
                .await
                .unwrap();
        let expected: &[&str] = if failures { &["retry"] } else { &[] };
        assert_eq!(retried, expected, "draft {index}");

        assert_eq!(
            recorded_checksum(&upgraded).await,
            shipped().checksum.as_ref()
        );
        let versions: Vec<i64> =
            sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&upgraded)
                .await
                .unwrap();
        let expected: Vec<i64> = MIGRATOR.iter().map(|migration| migration.version).collect();
        assert_eq!(versions, expected, "draft {index}");
        assert_eq!(schema_of(&upgraded).await, fresh_schema, "draft {index}");
        upgraded.close().await;

        let reopened = open_and_migrate(&db_path).await.unwrap();
        reopened.close().await;
    }
}

#[tokio::test]
async fn an_unknown_draft_or_one_with_later_migrations_is_still_refused() {
    let [.., linked] = drafts();
    let edited = format!("{linked}-- unrelated edit\n");
    for (draft, later) in [(edited.as_str(), false), (linked.as_str(), true)] {
        let home = tempfile::tempdir().unwrap();
        let db_path = home.path().join("data.db");
        let pool = database_on_draft(&db_path, draft).await;
        if later {
            let next = MIGRATOR
                .iter()
                .find(|migration| migration.version > PERSONAL_LESSONS_VERSION)
                .unwrap();
            sqlx::query(
                "INSERT INTO _sqlx_migrations \
                 (version, description, installed_on, success, checksum, execution_time) \
                 VALUES (?, ?, CURRENT_TIMESTAMP, 1, ?, 0)",
            )
            .bind(next.version)
            .bind(next.description.as_ref())
            .bind(next.checksum.as_ref())
            .execute(&pool)
            .await
            .unwrap();
        }
        let before = recorded_checksum(&pool).await;
        pool.close().await;

        let reopened = open_and_migrate(&db_path).await;
        assert!(refused(&reopened), "later: {later}");
        let pool = init_pool(&db_path).await.unwrap();
        assert_eq!(recorded_checksum(&pool).await, before);
        let search_text: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bot_personal_lessons') \
             WHERE name = 'search_text')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!search_text, "a refused database keeps its draft tables");
        pool.close().await;
    }
}
