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
    // Concurrent fixture children can retain a forked descriptor until exec.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while acquire_lock(tmp.path()).is_err() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn staged_metadata_is_read_from_its_record_and_ignores_missing_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("updates")).unwrap();
    let staged = StagedUpdate {
        version: "9.9.9".into(),
        path: updates::staged_binary_path(tmp.path(), "9.9.9"),
        sha256: "00".repeat(32),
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
fn a_staged_record_naming_any_other_file_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("updates")).unwrap();
    let elsewhere = tmp.path().join("payload.sh");
    std::fs::write(&elsewhere, b"#!/bin/sh\n").unwrap();
    let canonical = updates::staged_binary_path(tmp.path(), "9.9.9");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, &canonical).unwrap();
    for (version, path) in [
        ("9.9.9", elsewhere.clone()),
        ("9.9.9", tmp.path().join("updates/candidate")),
        ("not-a-version", canonical.clone()),
        #[cfg(unix)]
        ("9.9.9", canonical.clone()),
    ] {
        let staged = StagedUpdate {
            version: version.into(),
            path,
            sha256: "00".repeat(32),
        };
        std::fs::write(
            tmp.path().join("updates/staged.json"),
            serde_json::to_vec(&staged).unwrap(),
        )
        .unwrap();
        assert!(staged_update(tmp.path()).is_none(), "{staged:?}");
    }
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
fn interrupted_validation_restores_database_and_executable() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    std::fs::create_dir_all(home.join("updates")).unwrap();
    let executable = home.join("rushdino");
    let database = home.join("state.db");
    for (path, bytes) in [(&executable, b"old bin".as_slice()), (&database, b"old db")] {
        std::fs::write(path, bytes).unwrap();
    }
    let candidate = home.join("candidate");
    std::fs::write(&candidate, b"new bin").unwrap();
    let staged = StagedUpdate {
        version: "9.0.0".into(),
        path: candidate,
        sha256: hex::encode(Sha256::digest(b"new bin")),
    };
    let backup = InstallBackup {
        executable: executable.clone(),
        binary_backup: home.join("updates/old-bin"),
        database: database.clone(),
        database_backup: home.join("updates/old-db"),
        phase: "validating".into(),
        version: staged.version.clone(),
    };
    std::fs::copy(&database, &backup.database_backup).unwrap();
    prepare_install(home, &staged, &backup).unwrap();
    replace_from(&staged.path, &executable).unwrap();
    std::fs::write(&database, b"candidate migration").unwrap();
    std::fs::write(home.join("state.db-wal"), b"candidate wal").unwrap();
    restore_install(&backup).unwrap();
    assert_eq!(std::fs::read(executable).unwrap(), b"old bin");
    assert_eq!(std::fs::read(database).unwrap(), b"old db");
    assert!(!home.join("state.db-wal").exists());
}

#[test]
fn activated_install_cannot_restore_old_database() {
    let root = tempfile::tempdir().unwrap();
    let backup = InstallBackup {
        executable: root.path().join("binary"),
        binary_backup: root.path().join("old"),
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

#[cfg(unix)]
struct ManagedFixture {
    home: tempfile::TempDir,
    executable: PathBuf,
}

#[cfg(unix)]
impl ManagedFixture {
    fn new(mode: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        updates::directory(home.path()).unwrap();
        std::fs::write(home.path().join("mode"), mode).unwrap();
        let executable = home.path().join("fixture");
        // Resolve shims before starting the fixture's deliberately short startup grace.
        let python = std::process::Command::new("python3")
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .unwrap();
        assert!(python.status.success());
        let python = String::from_utf8(python.stdout).unwrap();
        // Each generation owns its listener; no server or operator home is shared.
        std::fs::write(
            &executable,
            format!(
                "#!{}\n{}",
                python.trim(),
                r#"
import http.server,json,os,pathlib,signal,time
home=pathlib.Path(os.environ['RUSHDINO_HOME'])
def terminate(*args):
    with (home/'terms').open('a') as log: log.write('%.6f\n'%time.monotonic())
signal.signal(signal.SIGTERM,terminate)
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests=getattr(self.server,'requests',0)+1
        with (home/'probes').open('a') as log: log.write(self.path+'\n')
        mode=(home/'mode').read_text()
        if mode=='hung' or (mode=='briefly-healthy' and self.server.requests>1):
            time.sleep(60)
            return
        body=json.dumps(dict(status='ok',update_validation=mode=='validation')).encode()
        if mode=='oversized': body=b' '*16385
        if mode=='malformed': body=b'{'
        unavailable=mode=='unavailable' or (mode=='flaky' and self.server.requests%3!=0)
        self.send_response(503 if unavailable else 200)
        self.send_header('Content-Length',str(len(body)))
        self.end_headers()
        if mode=='body-hung':
            time.sleep(60)
            return
        self.wfile.write(body)
    def log_message(self,*args): pass
server=http.server.HTTPServer(('127.0.0.1',0),Handler)
(home/'endpoint').write_text('http://127.0.0.1:%d/healthz'%server.server_port)
with (home/'starts').open('a') as log:
    log.write('%d %.6f\n'%(os.getpid(),time.monotonic()))
server.serve_forever()
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { home, executable }
    }

    fn endpoint(&self) -> Result<String> {
        Ok(std::fs::read_to_string(self.home.path().join("endpoint"))?)
    }

    fn starts(&self) -> Vec<(u32, f64)> {
        std::fs::read_to_string(self.home.path().join("starts"))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let (pid, at) = line.split_once(' ').unwrap();
                (pid.parse().unwrap(), at.parse().unwrap())
            })
            .collect()
    }

    async fn wait_for_starts(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.starts().len() < count {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn wait_for_termination(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !self.home.path().join("terms").exists() {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn wait_for_probes(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while std::fs::read_to_string(self.home.path().join("probes"))
                .unwrap_or_default()
                .lines()
                .count()
                < count
            {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[cfg(unix)]
fn fast_watchdog() -> WatchdogPolicy {
    WatchdogPolicy {
        startup_grace: Duration::from_secs(2),
        probe_interval: Duration::from_millis(30),
        probe_timeout: Duration::from_millis(60),
        failure_threshold: 3,
        healthy_reset: Duration::from_secs(60),
        restart_backoff: Duration::from_millis(150),
        max_restarts: 2,
        stop_grace: Duration::from_millis(30),
    }
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_keeps_idle_backend_and_recovers_after_sustained_health() {
    let fixture = ManagedFixture::new("healthy");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let supervise = run_managed_at(
        fixture.home.path(),
        &fixture.executable,
        || fixture.endpoint(),
        WatchdogPolicy {
            max_restarts: 1,
            healthy_reset: Duration::from_millis(200),
            ..fast_watchdog()
        },
        async {
            let _ = stopped.await;
        },
    );
    let exercise = async {
        fixture.wait_for_starts(1).await;
        sleep(fast_watchdog().startup_grace + Duration::from_millis(600)).await;
        assert_eq!(fixture.starts().len(), 1, "idle is not a stalled backend");
        assert!(std::fs::read_to_string(fixture.home.path().join("probes"))
            .unwrap()
            .lines()
            .all(|path| path == "/healthz"));
        std::fs::write(fixture.home.path().join("mode"), "hung").unwrap();
        fixture.wait_for_starts(2).await;
        std::fs::write(fixture.home.path().join("mode"), "healthy").unwrap();
        sleep(fast_watchdog().startup_grace + Duration::from_millis(600)).await;
        assert_eq!(
            fixture.starts().len(),
            2,
            "a healthy replacement stays running"
        );
        std::fs::write(fixture.home.path().join("mode"), "hung").unwrap();
        fixture.wait_for_starts(3).await;
        std::fs::write(fixture.home.path().join("mode"), "healthy").unwrap();
        fixture.wait_for_probes(3).await;
        assert_eq!(
            fixture.starts().len(),
            3,
            "sustained health replenishes the budget"
        );
        stop.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(supervise, exercise);
    result.unwrap();
    for (pid, _) in fixture.starts() {
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1, "child is reaped");
    }
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_exhausts_budget_across_unhealthy_generations_with_backoff() {
    let fixture = ManagedFixture::new("briefly-healthy");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let policy = WatchdogPolicy {
        restart_backoff: Duration::from_millis(400),
        ..fast_watchdog()
    };
    let supervise = run_managed_at(
        fixture.home.path(),
        &fixture.executable,
        || fixture.endpoint(),
        policy,
        async {
            let _ = stopped.await;
        },
    );
    let exercise = async {
        fixture.wait_for_starts(3).await;
        // Longer than detection plus even the final retry delay; exhaustion must
        // leave the launcher alive, rather than being relaunched with a new budget.
        sleep(policy.startup_grace + Duration::from_secs(2)).await;
        assert_eq!(fixture.starts().len(), 3);
        let pid = fixture.starts()[2].0;
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        stop.send(())
            .expect("launcher must still be supervising after exhaustion");
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(supervise, exercise)
    })
    .await
    .expect("unhealthy spawns must not replenish the budget");
    result.unwrap();
    let starts = fixture.starts();
    assert_eq!(starts.len(), 3, "initial child plus two automatic retries");
    let terms: Vec<f64> = std::fs::read_to_string(fixture.home.path().join("terms"))
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect();
    assert_eq!(
        terms.len(),
        3,
        "even the final unhealthy child is terminated"
    );
    assert!(
        starts[1].1 - terms[0] >= 0.4,
        "first retry waits its backoff"
    );
    assert!(
        starts[2].1 - terms[1] >= 0.8,
        "second retry doubles the backoff"
    );
    for (pid, _) in starts {
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
    }
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_shutdown_interrupts_a_probe_and_a_restart_backoff() {
    for during_backoff in [false, true] {
        let fixture = ManagedFixture::new("hung");
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let policy = WatchdogPolicy {
            probe_timeout: if during_backoff {
                Duration::from_millis(60)
            } else {
                Duration::from_secs(30)
            },
            restart_backoff: Duration::from_secs(30),
            ..fast_watchdog()
        };
        let supervise = run_managed_at(
            fixture.home.path(),
            &fixture.executable,
            || fixture.endpoint(),
            policy,
            async {
                let _ = stopped.await;
            },
        );
        let exercise = async {
            fixture.wait_for_starts(1).await;
            if during_backoff {
                fixture.wait_for_termination().await;
                sleep(Duration::from_millis(100)).await;
            } else {
                tokio::time::timeout(Duration::from_secs(10), async {
                    while !fixture.home.path().join("probes").exists() {
                        sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
            }
            let sent_at = tokio::time::Instant::now();
            stop.send(()).unwrap();
            sent_at
        };
        let (result, sent_at) = tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(supervise, exercise)
        })
        .await
        .expect("shutdown must not wait for a 30-second probe/backoff");
        result.unwrap();
        assert!(sent_at.elapsed() < Duration::from_secs(2));
        assert_eq!(fixture.starts().len(), 1);
    }
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_preserves_update_guards_and_explicit_restart() {
    for guard in ["installing.json", "failure.json"] {
        let fixture = ManagedFixture::new("hung");
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let supervise = run_managed_at(
            fixture.home.path(),
            &fixture.executable,
            || fixture.endpoint(),
            fast_watchdog(),
            async {
                let _ = stopped.await;
            },
        );
        let exercise = async {
            fixture.wait_for_starts(1).await;
            let guard = fixture.home.path().join("updates").join(guard);
            std::fs::write(&guard, b"retained repair evidence").unwrap();
            let apply = fixture.home.path().join("updates/apply-request");
            std::fs::write(&apply, b"explicit apply").unwrap();
            sleep(Duration::from_millis(900)).await;
            assert_eq!(
                fixture.starts().len(),
                1,
                "watchdog cannot bypass update repair"
            );
            let restart = fixture.home.path().join("updates/restart-request");
            std::fs::write(&restart, b"explicit restart").unwrap();
            fixture.wait_for_starts(2).await;
            assert!(!restart.exists(), "the explicit restart was consumed");
            assert_eq!(std::fs::read(&guard).unwrap(), b"retained repair evidence");
            assert_eq!(std::fs::read(&apply).unwrap(), b"explicit apply");
            stop.send(()).unwrap();
        };
        let (result, ()) = tokio::join!(supervise, exercise);
        result.unwrap();
    }
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_cannot_restart_if_update_guard_appears_during_backoff() {
    let fixture = ManagedFixture::new("hung");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let policy = WatchdogPolicy {
        restart_backoff: Duration::from_millis(400),
        ..fast_watchdog()
    };
    let supervise = run_managed_at(
        fixture.home.path(),
        &fixture.executable,
        || fixture.endpoint(),
        policy,
        async {
            let _ = stopped.await;
        },
    );
    let exercise = async {
        fixture.wait_for_termination().await;
        std::fs::write(
            fixture.home.path().join("updates/installing.json"),
            b"activation repair",
        )
        .unwrap();
        sleep(Duration::from_millis(900)).await;
        assert_eq!(fixture.starts().len(), 1);
        stop.send(()).unwrap();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(supervise, exercise)
    })
    .await
    .unwrap();
    result.unwrap();
    assert_eq!(fixture.starts().len(), 1);
    assert_eq!(
        std::fs::read(fixture.home.path().join("updates/installing.json")).unwrap(),
        b"activation repair"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn managed_watchdog_grants_startup_grace_and_requires_consecutive_failures() {
    let fixture = ManagedFixture::new("unavailable");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let supervise = run_managed_at(
        fixture.home.path(),
        &fixture.executable,
        || fixture.endpoint(),
        fast_watchdog(),
        async {
            let _ = stopped.await;
        },
    );
    let exercise = async {
        fixture.wait_for_starts(1).await;
        sleep(Duration::from_millis(200)).await;
        assert!(
            !fixture.home.path().join("probes").exists(),
            "startup is not probed prematurely"
        );
        std::fs::write(fixture.home.path().join("mode"), "flaky").unwrap();
        fixture.wait_for_probes(12).await;
        assert_eq!(
            fixture.starts().len(),
            1,
            "each third successful probe breaks the failure streak"
        );
        stop.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(supervise, exercise);
    result.unwrap();
}

#[tokio::test]
#[cfg(unix)]
async fn managed_health_probe_bounds_headers_body_and_rejects_invalid_health() {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    for (mode, healthy) in [
        ("healthy", true),
        ("unavailable", false),
        ("validation", false),
        ("malformed", false),
        ("oversized", false),
        ("body-hung", false),
        ("hung", false),
    ] {
        let fixture = ManagedFixture::new(mode);
        let mut child = spawn_server_at(&fixture.executable, fixture.home.path()).unwrap();
        fixture.wait_for_starts(1).await;
        let started = tokio::time::Instant::now();
        assert_eq!(
            probe_health(
                &client,
                &fixture.endpoint().unwrap(),
                Duration::from_millis(100)
            )
            .await,
            healthy,
            "{mode}",
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{mode}: probe must be bounded"
        );
        assert!(
            child.try_wait().unwrap().is_none(),
            "the probe does not kill the child"
        );
        assert!(terminate_child(&mut child, Duration::from_millis(30))
            .await
            .unwrap());
        assert!(child.try_wait().unwrap().is_some());
    }
}
