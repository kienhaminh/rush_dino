use super::*;
use sqlx::{Connection, SqliteConnection};

async fn count(path: &Path) -> i64 {
    let mut db = SqliteConnection::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    sqlx::query_scalar("SELECT COUNT(*) FROM items")
        .fetch_one(&mut db)
        .await
        .unwrap()
}

/// The copy holds rows still in the source's WAL, replaces a committed file at the target, and
/// leaves the source alone.
#[tokio::test]
async fn sqlite_copy_is_a_consistent_snapshot_that_replaces_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("live.sqlite");
    let mut live = SqliteConnectOptions::new()
        .filename(&source)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .connect()
        .await
        .unwrap();
    sqlx::query("PRAGMA wal_autocheckpoint = 0")
        .execute(&mut live)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE items (name TEXT)")
        .execute(&mut live)
        .await
        .unwrap();
    sqlx::query("INSERT INTO items VALUES ('a'), ('b')")
        .execute(&mut live)
        .await
        .unwrap();
    let target = dir.path().join("worktree/data/dev.sqlite");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"committed placeholder").unwrap();
    std::fs::write(dir.path().join("worktree/data/dev.sqlite-wal"), b"stale").unwrap();

    copy_sqlite(&source, &target).await.unwrap();
    assert_eq!(count(&target).await, 2);
    assert!(!dir.path().join("worktree/data/dev.sqlite-wal").exists());
    sqlx::query("INSERT INTO items VALUES ('prototype')")
        .execute(
            &mut SqliteConnection::connect(&format!("sqlite://{}", target.display()))
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(count(&target).await, 3);
    let live_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items")
        .fetch_one(&mut live)
        .await
        .unwrap();
    assert_eq!(live_rows, 2, "the source database is untouched");

    let missing = copy_sqlite(&dir.path().join("none.sqlite"), &target)
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("does not exist"), "{missing}");
}
