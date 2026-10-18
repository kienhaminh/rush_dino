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

#[test]
fn admin_url_must_be_tcp_loopback_and_never_prints_its_password() {
    let admin = AdminUrl::parse("postgres://app:p%40ss%3Aword@localhost/postgres").unwrap();
    assert_eq!(admin.password.as_deref(), Some("p@ss:word"));
    assert_eq!(
        admin.database_url("rushdino_env_ab12"),
        "postgres://app:p%40ss%3Aword@127.0.0.1:5432/rushdino_env_ab12"
    );
    assert!(!format!("{admin:?}").contains("p@ss"));
    let vars = admin.variables();
    assert!(vars.contains(&("PGPASSWORD", "p@ss:word".to_owned())));
    assert!(vars.contains(&("PGHOST", "127.0.0.1".to_owned())));
    let no_password = AdminUrl::parse("postgresql://kien@127.0.0.1:6543/db").unwrap();
    assert_eq!(
        no_password.database_url("x"),
        "postgres://kien@127.0.0.1:6543/x"
    );
    assert!(!no_password
        .variables()
        .iter()
        .any(|(k, _)| *k == "PGPASSWORD"));
    for (bad, why) in [
        ("postgres://app:secret@db.example.com/postgres", "loopback"),
        ("postgres:///postgres?host=/tmp", "loopback"),
        ("postgres://127.0.0.1/postgres", "no user"),
        ("mysql://app:secret@127.0.0.1/db", "scheme"),
        ("not a url", "not a URL"),
    ] {
        let error = AdminUrl::parse(bad).unwrap_err().to_string();
        assert!(error.contains(why), "{bad}: {error}");
        assert!(!error.contains("secret"), "{error}");
    }
}

fn fake_bin(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn bin_dir_is_the_first_with_both_tools() {
    let dir = tempfile::tempdir().unwrap();
    let only_create = dir.path().join("a");
    let both = dir.path().join("b");
    std::fs::create_dir_all(&only_create).unwrap();
    std::fs::create_dir_all(&both).unwrap();
    fake_bin(&only_create, "createdb", "true");
    fake_bin(&both, "createdb", "true");
    fake_bin(&both, "dropdb", "true");
    let path = std::env::join_paths([&only_create]).unwrap();
    assert_eq!(
        find_bin_dir(Some(path.clone()), std::slice::from_ref(&both)),
        Some(both.clone())
    );
    assert_eq!(find_bin_dir(Some(path), &[]), None);
}

/// `createdb` and `dropdb` get the credential as `PG*` variables, not arguments, and nothing
/// else from the server's environment.
#[tokio::test]
async fn createdb_and_dropdb_get_credentials_only_through_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("calls.log");
    let record = format!(
        "printf '%s|%s|%s|%s|%s\\n' \"$(basename \"$0\")\" \"$*\" \"$PGUSER@$PGHOST:$PGPORT/$PGDATABASE\" \"$PGPASSWORD\" \"${{CARGO_MANIFEST_DIR:-}}\" >> {}",
        log.display()
    );
    fake_bin(dir.path(), "createdb", &record);
    fake_bin(dir.path(), "dropdb", &record);
    let admin = AdminUrl::parse("postgres://app:s3cret@127.0.0.1:55432/postgres").unwrap();
    create_database(dir.path(), &admin, "shop_seed", "rushdino_env_ab12")
        .await
        .unwrap();
    drop_database(dir.path(), &admin, "rushdino_env_ab12")
        .await
        .unwrap();
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls,
        "createdb|-T shop_seed rushdino_env_ab12|app@127.0.0.1:55432/postgres|s3cret|\n\
         dropdb|--if-exists rushdino_env_ab12|app@127.0.0.1:55432/postgres|s3cret|\n"
    );

    fake_bin(
        dir.path(),
        "dropdb",
        "echo 'database is being accessed' >&2; exit 1",
    );
    let error = drop_database(dir.path(), &admin, "rushdino_env_ab12")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("being accessed"), "{error}");
    assert!(!error.contains("s3cret"), "{error}");
}

/// Against a real server: `RUSHDINO_TEST_POSTGRES_URL=postgres://user[:pass]@127.0.0.1:port/postgres
/// cargo test -p rushdino-server --lib real_postgres -- --ignored`.
#[tokio::test]
#[ignore = "needs a local Postgres in RUSHDINO_TEST_POSTGRES_URL"]
async fn real_postgres_clones_a_template_and_drops_it() {
    let admin = AdminUrl::parse(&std::env::var("RUSHDINO_TEST_POSTGRES_URL").unwrap()).unwrap();
    let bin = find_bin_dir(std::env::var_os("PATH"), &well_known_bin_dirs()).expect("createdb");
    let psql = |database: &str, sql: &str| {
        let output = std::process::Command::new(bin.join("psql"))
            .args(["-XAtq", "-d", database, "-c", sql])
            .envs(
                admin
                    .variables()
                    .into_iter()
                    .filter(|(k, _)| *k != "PGDATABASE"),
            )
            .output()
            .unwrap();
        assert!(output.status.success(), "{sql}: {output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    psql("postgres", "DROP DATABASE IF EXISTS rushdino_test_seed");
    psql("postgres", "CREATE DATABASE rushdino_test_seed");
    psql(
        "rushdino_test_seed",
        "CREATE TABLE items (name text); INSERT INTO items VALUES ('a'), ('b')",
    );
    let database = database_name("realtest");
    drop_database(&bin, &admin, &database).await.unwrap();
    create_database(&bin, &admin, "rushdino_test_seed", &database)
        .await
        .unwrap();
    psql(&database, "INSERT INTO items VALUES ('prototype')");
    assert_eq!(psql(&database, "SELECT count(*) FROM items"), "3");
    assert_eq!(
        psql("rushdino_test_seed", "SELECT count(*) FROM items"),
        "2"
    );
    drop_database(&bin, &admin, &database).await.unwrap();
    assert_eq!(
        psql(
            "postgres",
            &format!("SELECT count(*) FROM pg_database WHERE datname = '{database}'")
        ),
        "0"
    );
    psql("postgres", "DROP DATABASE rushdino_test_seed");
}
