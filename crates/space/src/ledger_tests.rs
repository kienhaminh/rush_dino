use std::sync::Arc;

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{db, AppError};
use sqlx::SqlitePool;

use super::*;
use crate::{SpaceMigration, SpaceReader};

struct TestSpace {
    id: &'static str,
    migrations: &'static [SpaceMigration],
}

impl Space for TestSpace {
    fn id(&self) -> &'static str {
        self.id
    }
    fn description(&self) -> &'static str {
        "test space"
    }
    fn migrations(&self) -> &'static [SpaceMigration] {
        self.migrations
    }
    fn main_tools(&self, _reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        Vec::new()
    }
}

const NOTES_V1: SpaceMigration = SpaceMigration {
    version: 1,
    description: "items",
    sql: "CREATE TABLE notes_items (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
          CREATE INDEX notes_items_body ON notes_items (body);
          CREATE TABLE notes_audit (item INTEGER NOT NULL);
          CREATE TRIGGER notes_items_audit AFTER INSERT ON notes_items
          BEGIN INSERT INTO notes_audit (item) VALUES (NEW.id); END;
          INSERT INTO notes_items (body) VALUES ('seed');",
};
const NOTES_V2: SpaceMigration = SpaceMigration {
    version: 2,
    description: "tags",
    sql: "CREATE TABLE notes_tags (item INTEGER NOT NULL REFERENCES notes_items(id), tag TEXT NOT NULL);
          CREATE VIEW notes_tagged AS SELECT body, tag FROM notes_items JOIN notes_tags ON item = id;",
};
static NOTES: [SpaceMigration; 2] = [NOTES_V1, NOTES_V2];

async fn fixture(
    spaces: Vec<Arc<dyn Space>>,
) -> (tempfile::TempDir, SqlitePool, Result<SpaceLedger>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    let pool = db::open_and_migrate(&path).await.unwrap();
    let ledger = SpaceLedger::new(pool.clone(), &path, spaces).await;
    (dir, pool, ledger)
}

async fn schema(pool: &SqlitePool) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .fetch_all(pool)
        .await
        .unwrap()
}

fn notes(migrations: &'static [SpaceMigration]) -> Arc<dyn Space> {
    Arc::new(TestSpace {
        id: "notes",
        migrations,
    })
}

#[tokio::test]
async fn uninstall_after_upgrade_restores_the_schema_before_install() {
    let (_dir, pool, ledger) = fixture(vec![notes(&NOTES[..1])]).await;
    let ledger = ledger.unwrap();
    let pristine = schema(&pool).await;

    ledger.install("notes").await.unwrap();
    let seeded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(seeded, 1, "the trigger created by the migration fires");

    // A later build ships v2: installing again applies only what is missing.
    let upgraded = SpaceLedger::new(pool.clone(), &ledger.db_path, vec![notes(&NOTES)])
        .await
        .unwrap();
    upgraded.install("notes").await.unwrap();
    upgraded.install("notes").await.unwrap();
    let versions: Vec<i64> = sqlx::query_scalar(
        "SELECT version FROM space_migrations WHERE space_id = 'notes' ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(versions, [1, 2]);
    assert!(upgraded.status().await.unwrap()[0].installed);

    let reader = upgraded.reader().await.unwrap();
    let body: String =
        sqlx::query_scalar("SELECT body FROM notes_tagged UNION SELECT body FROM notes_items")
            .fetch_one(reader.pool())
            .await
            .unwrap();
    assert_eq!(body, "seed");
    let write = sqlx::query("INSERT INTO notes_items (body) VALUES ('x')")
        .execute(reader.pool())
        .await;
    assert!(write.is_err(), "the reader handle cannot write");

    // Space tables that reference each other still come out cleanly.
    sqlx::query("INSERT INTO notes_tags (item, tag) VALUES (1, 'kept')")
        .execute(&pool)
        .await
        .unwrap();

    let backup = upgraded.uninstall("notes").await.unwrap();
    assert_eq!(schema(&pool).await, pristine);
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM space_migrations) + (SELECT COUNT(*) FROM space_objects)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
    assert!(
        backup.exists(),
        "uninstall keeps a copy taken before dropping"
    );
    assert!(!upgraded.status().await.unwrap()[0].installed);
    assert!(matches!(
        upgraded.uninstall("notes").await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_migration_that_reaches_outside_its_prefix_is_rolled_back() {
    static ALTERS_CORE: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "alters core",
        sql: "CREATE TABLE notes_ok (id INTEGER); ALTER TABLE space_objects ADD COLUMN extra TEXT;",
    }];
    static UNPREFIXED: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "unprefixed",
        sql: "CREATE TABLE notes_ok (id INTEGER); CREATE TABLE stray (id INTEGER);",
    }];
    static INDEX_ON_CORE: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "index on a core table",
        sql: "CREATE INDEX notes_by_kind ON space_objects (kind);",
    }];
    static WRITES_LEDGER: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "claims a core table",
        sql: "CREATE TABLE notes_ok (id INTEGER);
              INSERT INTO space_objects (space_id, kind, name) VALUES ('notes', 'table', 'space_migrations');",
    }];
    for (label, migrations, code) in [
        (
            "alters a core table",
            &ALTERS_CORE[..],
            "space_touched_core",
        ),
        (
            "creates an unprefixed table",
            &UNPREFIXED[..],
            "space_object_unprefixed",
        ),
        (
            "indexes a core table",
            &INDEX_ON_CORE[..],
            "space_object_unprefixed",
        ),
        (
            "writes a core name into the ledger",
            &WRITES_LEDGER[..],
            "space_touched_core",
        ),
    ] {
        let (_dir, pool, ledger) = fixture(vec![notes(migrations)]).await;
        let ledger = ledger.unwrap();
        let pristine = schema(&pool).await;
        let refused = ledger.install("notes").await;
        assert!(
            matches!(refused, Err(AppError::Refused { code: got, .. }) if got == code),
            "{label}: {refused:?}"
        );
        assert_eq!(
            schema(&pool).await,
            pristine,
            "{label}: nothing is left behind"
        );
        assert!(!ledger.is_installed("notes").await.unwrap(), "{label}");
    }
}

#[tokio::test]
async fn a_changed_migration_is_refused_after_it_was_applied() {
    static EDITED: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "items",
        sql: "CREATE TABLE notes_items (id INTEGER PRIMARY KEY);",
    }];
    let (_dir, pool, ledger) = fixture(vec![notes(&NOTES[..1])]).await;
    let ledger = ledger.unwrap();
    ledger.install("notes").await.unwrap();
    let edited = SpaceLedger::new(pool.clone(), &ledger.db_path, vec![notes(&EDITED)])
        .await
        .unwrap();
    assert!(matches!(
        edited.install("notes").await,
        Err(AppError::Conflict(_))
    ));
}

#[tokio::test]
async fn a_listed_space_needs_a_valid_unique_id_clear_of_core_names() {
    for (label, spaces) in [
        (
            "uppercase id",
            vec![Arc::new(TestSpace {
                id: "Notes",
                migrations: &NOTES,
            }) as Arc<dyn Space>],
        ),
        (
            "leading digit",
            vec![Arc::new(TestSpace {
                id: "1notes",
                migrations: &NOTES,
            }) as Arc<dyn Space>],
        ),
        ("listed twice", vec![notes(&NOTES), notes(&NOTES)]),
        (
            "prefixes a core table",
            vec![Arc::new(TestSpace {
                id: "space",
                migrations: &NOTES,
            }) as Arc<dyn Space>],
        ),
        ("no migrations", vec![notes(&[])]),
    ] {
        let (_dir, _pool, ledger) = fixture(spaces).await;
        assert!(matches!(ledger, Err(AppError::Validation(_))), "{label}");
    }
}

#[tokio::test]
async fn an_object_dropped_and_recreated_across_migrations_stays_in_the_ledger_once() {
    static RENAMES: [SpaceMigration; 3] = [
        SpaceMigration {
            version: 1,
            description: "draft",
            sql: "CREATE TABLE notes_draft (id INTEGER); CREATE TABLE notes_items (id INTEGER);",
        },
        SpaceMigration {
            version: 2,
            description: "drop both",
            sql: "DROP TABLE notes_draft; DROP TABLE notes_items;",
        },
        SpaceMigration {
            version: 3,
            description: "recreate items",
            sql: "CREATE TABLE notes_items (id INTEGER PRIMARY KEY, body TEXT);",
        },
    ];
    let (_dir, pool, ledger) = fixture(vec![notes(&RENAMES)]).await;
    let ledger = ledger.unwrap();
    let pristine = schema(&pool).await;
    ledger.install("notes").await.unwrap();
    let owned: Vec<String> =
        sqlx::query_scalar("SELECT name FROM space_objects WHERE space_id = 'notes'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(owned, ["notes_items"]);

    // A failed first attempt must not block the retry on its backup file.
    let first = ledger.uninstall("notes").await.unwrap();
    assert_eq!(schema(&pool).await, pristine);
    ledger.install("notes").await.unwrap();
    let second = ledger.uninstall("notes").await.unwrap();
    assert_ne!(first, second);
}

#[tokio::test]
async fn a_migration_may_not_write_core_rows_or_end_its_own_transaction() {
    static DELETES_CORE: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "clears a core table",
        sql: "CREATE TABLE notes_ok (id INTEGER); DELETE FROM schema_marker_probe;",
    }];
    static COMMITS: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "commits half of itself",
        sql: "CREATE TABLE notes_a (id INTEGER); COMMIT; CREATE TABLE notes_b (id INTEGER);",
    }];
    static ROLLS_BACK: [SpaceMigration; 1] = [SpaceMigration {
        version: 1,
        description: "rolls back and carries on",
        sql: "CREATE TABLE notes_a (id INTEGER); ROLLBACK; CREATE TABLE notes_b (id INTEGER);",
    }];
    for (label, migrations) in [
        ("deletes core rows", &DELETES_CORE[..]),
        ("commits mid-migration", &COMMITS[..]),
        ("rolls back mid-migration", &ROLLS_BACK[..]),
    ] {
        let (_dir, pool, ledger) = fixture(vec![notes(migrations)]).await;
        let ledger = ledger.unwrap();
        sqlx::query("CREATE TABLE schema_marker_probe (id INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO schema_marker_probe VALUES (1)")
            .execute(&pool)
            .await
            .unwrap();
        let pristine = schema(&pool).await;
        let refused = ledger.install("notes").await;
        assert!(
            matches!(
                &refused,
                Err(AppError::Refused {
                    code: "space_touched_core",
                    ..
                })
            ),
            "{label}: {refused:?}"
        );
        assert_eq!(
            schema(&pool).await,
            pristine,
            "{label}: nothing is left behind"
        );
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schema_marker_probe")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 1, "{label}: core rows are untouched");
        assert!(!ledger.is_installed("notes").await.unwrap(), "{label}");
        // The guards and the commit hook do not outlive the migration on the pooled connection.
        sqlx::query("INSERT INTO schema_marker_probe VALUES (2)")
            .execute(&pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_failed_uninstall_leaves_no_backup_behind() {
    let (dir, pool, ledger) = fixture(vec![notes(&NOTES[..1])]).await;
    let ledger = ledger.unwrap();
    ledger.install("notes").await.unwrap();
    // A ledger row outside the Space's prefix makes the drop refuse.
    sqlx::query(
        "INSERT INTO space_objects (space_id, kind, name) VALUES ('notes', 'table', 'stray')",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        ledger.uninstall("notes").await,
        Err(AppError::Conflict(_))
    ));
    let backups = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".pre-uninstall-")
        })
        .count();
    assert_eq!(backups, 0);
    assert!(ledger.is_installed("notes").await.unwrap());
}
