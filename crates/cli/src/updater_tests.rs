use super::*;

#[test]
fn settings_round_trip_and_default_is_off_for_manual_use() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(read_settings(tmp.path()).unwrap().mode, None);
    write_settings(
        tmp.path(),
        Settings {
            mode: Some(UpdateMode::Download),
        },
    )
    .unwrap();
    assert_eq!(
        read_settings(tmp.path()).unwrap().mode,
        Some(UpdateMode::Download)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(settings_path(tmp.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn active_version_comparison_uses_numeric_release_order() {
    assert!(version_at_least("2.10.0", "2.9.9"));
    assert!(!version_at_least("2.9.0", "2.10.0"));
    assert!(version_at_least("v2.10.0", "2.10.0"));
}

#[test]
fn manager_lock_is_exclusive_per_home_and_released_on_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let first = acquire_lock(tmp.path()).unwrap();
    assert!(acquire_lock(tmp.path()).is_err());
    drop(first);
    assert!(acquire_lock(tmp.path()).is_ok());
}

#[test]
fn staged_metadata_is_read_from_its_record_and_ignores_missing_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("updates")).unwrap();
    let staged = StagedUpdate {
        version: "9.9.9".into(),
        path: tmp.path().join("updates/candidate"),
        sha256: "00".repeat(32),
        supervisor: None,
    };
    std::fs::write(
        tmp.path().join("updates/staged.json"),
        serde_json::to_vec(&staged).unwrap(),
    )
    .unwrap();
    assert!(staged_update(tmp.path()).is_none());
    std::fs::write(&staged.path, b"candidate").unwrap();
    assert_eq!(staged_update(tmp.path()).unwrap(), staged);
}

#[test]
fn tampered_staged_binary_is_rejected_before_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let candidate = tmp.path().join("candidate");
    std::fs::write(&candidate, b"changed executable").unwrap();
    let staged = StagedUpdate {
        version: "9.9.9".into(),
        path: candidate,
        sha256: "00".repeat(32),
        supervisor: None,
    };
    assert!(updates::verify_staged(&staged).is_err());
}

#[test]
fn post_install_failure_is_preserved_and_blocks_automatic_retry() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("updates")).unwrap();
    let failure = tmp.path().join("updates/failure.json");
    std::fs::write(&failure, r#"{"phase":"health-check"}"#).unwrap();
    let before = std::fs::read(&failure).unwrap();
    assert!(failure.exists());
    assert!(update_failed(tmp.path()));
    assert_eq!(std::fs::read(failure).unwrap(), before);
}

#[test]
fn interrupted_validation_restores_database_and_both_executables() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    std::fs::create_dir_all(home.join("updates")).unwrap();
    let executable = home.join("rushdino");
    let supervisor = home.join("rushdino-supervisor");
    let database = home.join("state.db");
    for (path, bytes) in [
        (&executable, b"old bin".as_slice()),
        (&supervisor, b"old helper"),
        (&database, b"old db"),
    ] {
        std::fs::write(path, bytes).unwrap();
    }
    let candidate = home.join("candidate");
    std::fs::write(&candidate, b"new bin").unwrap();
    let helper = home.join("candidate-helper");
    std::fs::write(&helper, b"new helper").unwrap();
    let staged = StagedUpdate {
        version: "9.0.0".into(),
        path: candidate,
        sha256: hex::encode(Sha256::digest(b"new bin")),
        supervisor: Some(updates::StagedArtifact {
            path: helper,
            sha256: hex::encode(Sha256::digest(b"new helper")),
        }),
    };
    let backup = InstallBackup {
        executable: executable.clone(),
        binary_backup: home.join("updates/old-bin"),
        supervisor: Some((supervisor.clone(), home.join("updates/old-helper"))),
        database: database.clone(),
        database_backup: home.join("updates/old-db"),
        phase: "validating".into(),
        version: staged.version.clone(),
    };
    std::fs::copy(&database, &backup.database_backup).unwrap();
    prepare_install(home, &staged, &backup).unwrap();
    replace_from(&staged.path, &executable).unwrap();
    replace_from(&staged.supervisor.as_ref().unwrap().path, &supervisor).unwrap();
    std::fs::write(&database, b"candidate migration").unwrap();
    std::fs::write(home.join("state.db-wal"), b"candidate wal").unwrap();
    restore_install(&backup).unwrap();
    assert_eq!(std::fs::read(executable).unwrap(), b"old bin");
    assert_eq!(std::fs::read(supervisor).unwrap(), b"old helper");
    assert_eq!(std::fs::read(database).unwrap(), b"old db");
    assert!(!home.join("state.db-wal").exists());
}

#[test]
fn activated_install_cannot_restore_old_database() {
    let root = tempfile::tempdir().unwrap();
    let backup = InstallBackup {
        executable: root.path().join("binary"),
        binary_backup: root.path().join("old"),
        supervisor: None,
        database: root.path().join("db"),
        database_backup: root.path().join("db.old"),
        phase: "activating".into(),
        version: "9.0.0".into(),
    };
    std::fs::write(&backup.database, b"new operator work").unwrap();
    let error = restore_install(&backup).unwrap_err();
    assert!(error.to_string().contains("activation"), "{error}");
    assert_eq!(
        std::fs::read(&backup.database).unwrap(),
        b"new operator work"
    );
}

#[test]
fn auto_install_only_owns_standard_raw_binary_locations() {
    let home = Path::new("/home/operator");
    assert!(install_location_supported(
        Path::new("/home/operator/.local/bin/rushdino"),
        Some(home)
    ));
    assert!(install_location_supported(
        Path::new("/usr/local/bin/rushdino"),
        Some(home)
    ));
    for path in [
        "/nix/store/package/bin/rushdino",
        "/opt/homebrew/Cellar/rushdino/1/bin/rushdino",
        "/tmp/source/target/release/rushdino",
        "/Applications/RushDino.app/Contents/MacOS/rushdino",
    ] {
        assert!(
            !install_location_supported(Path::new(path), Some(home)),
            "{path}"
        );
    }
}

#[cfg(unix)]
async fn executable_update_fixture(validation_fails: bool) {
    use sha2::{Digest, Sha256};
    use sqlx::Connection;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    updates::directory(home.path()).unwrap();
    let executable = home.path().join("rushdino");
    let original = b"#!/bin/sh\nexit 0\n";
    std::fs::write(&executable, original).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    let database = home.path().join("data.db");
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&database)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::query("CREATE TABLE update_maintenance (singleton INTEGER); CREATE TABLE notes (value TEXT); INSERT INTO notes VALUES ('old');")
        .execute(&mut connection).await.unwrap();
    connection.close().await.unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let config = rushdino_common::AppConfig {
        db_path: database.clone(),
        host: "127.0.0.1".into(),
        port,
        ..rushdino_common::AppConfig::default()
    };
    let candidate = home.path().join("candidate");
    let script = format!(
        r#"#!/usr/bin/env python3
import http.server,json,sqlite3,sys
validation='validate-server' in sys.argv
connection=sqlite3.connect({database})
connection.execute('INSERT INTO notes VALUES (?)', ('candidate' if validation else 'new-work',))
connection.commit()
connection.close()
if validation and {fails}:
    raise SystemExit(2)
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body=json.dumps(dict(status='ok',version='9.0.0',update_validation=validation)).encode()
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.send_header('Content-Length',str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self,*args): pass
class Server(http.server.HTTPServer): allow_reuse_address=True
Server(('127.0.0.1',{port}),Handler).serve_forever()
"#,
        database = serde_json::to_string(database.to_str().unwrap()).unwrap(),
        fails = if validation_fails { "True" } else { "False" }
    );
    std::fs::write(&candidate, &script).unwrap();
    std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o755)).unwrap();
    let staged = StagedUpdate {
        version: "9.0.0".into(),
        path: candidate,
        sha256: hex::encode(Sha256::digest(script.as_bytes())),
        supervisor: None,
    };
    let mut child = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .unwrap();
    child.wait().await.unwrap();
    let result =
        install_and_restart_at(home.path(), &staged, &mut child, &executable, &config).await;
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&database),
    )
    .await
    .unwrap();
    let notes: Vec<String> = sqlx::query_scalar("SELECT value FROM notes ORDER BY rowid")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    if validation_fails {
        assert!(result.is_err());
        assert_eq!(std::fs::read(&executable).unwrap(), original);
        assert_eq!(notes, ["old"]);
        assert!(home.path().join("updates/failure.json").exists());
    } else {
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(std::fs::read(&executable).unwrap(), script.as_bytes());
        assert_eq!(notes, ["old", "candidate", "new-work"]);
        assert!(home.path().join("updates/last-update.json").exists());
    }
    assert!(!home.path().join("updates/installing.json").exists());
    stop_child(&mut child).await.unwrap();
    connection.close().await.unwrap();
}

#[tokio::test]
#[cfg(unix)]
async fn candidate_validation_failure_rolls_back_before_work_is_activated() {
    executable_update_fixture(true).await;
}

#[tokio::test]
#[cfg(unix)]
async fn successful_candidate_becomes_the_healthy_running_version() {
    executable_update_fixture(false).await;
}
