use super::{active_work, refuse_after_failed_update};

#[tokio::test]
async fn readiness_counts_running_dreams_and_ignores_completed_runs() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();

    assert!(active_work(&pool).await.unwrap().is_empty());

    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'running', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(active_work(&pool).await.unwrap(), ["dream_run"]);

    sqlx::query(
        "UPDATE dream_runs SET status = 'completed', finished_at = 'later' WHERE id = 'dream'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(active_work(&pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn durable_lease_refuses_new_work_but_expires_after_updater_disappears() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,1,unixepoch()+60)").execute(&pool).await.unwrap();
    let start = "INSERT INTO dream_runs (id,trigger,status,started_at) VALUES ('dream','manual','running','now')";
    let error = sqlx::query(start).execute(&pool).await.unwrap_err();
    assert!(error.to_string().contains("update_maintenance"), "{error}");
    sqlx::query("UPDATE update_maintenance SET expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(start).execute(&pool).await.unwrap();
    assert_eq!(super::active_work(&pool).await.unwrap(), ["dream_run"]);
}

#[test]
fn an_apply_request_is_refused_while_a_failed_update_is_recorded() {
    let updates = tempfile::tempdir().unwrap();
    assert!(refuse_after_failed_update(updates.path()).is_ok());
    std::fs::write(
        updates.path().join("failure.json"),
        r#"{"version":"9.0.0","message":"candidate failed validation health check"}"#,
    )
    .unwrap();
    let error = refuse_after_failed_update(updates.path())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("9.0.0") && error.contains("updates retry"),
        "{error}"
    );
    std::fs::write(updates.path().join("installing.json"), "{}").unwrap();
    let error = refuse_after_failed_update(updates.path())
        .unwrap_err()
        .to_string();
    assert!(error.contains("repair"), "{error}");
}

#[tokio::test]
async fn passive_readiness_check_acquires_no_maintenance_lease() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let safety = rushdino_agent::safety::Safety::load(pool.clone(), 3)
        .await
        .unwrap();
    let bg = rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));

    let idle = super::readiness_snapshot_with(&pool, &bg).await.unwrap();
    assert!(idle.ready);
    assert_eq!(idle.lease_seconds, 0);
    assert!(!safety.maintenance.maintenance());
    let lease_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM update_maintenance")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(lease_rows, 0);

    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'running', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let busy = super::readiness_snapshot_with(&pool, &bg).await.unwrap();
    assert!(!busy.ready);
    assert_eq!(busy.busy, vec!["dream_run".to_owned()]);
    assert_eq!(busy.lease_seconds, 0);
}

#[test]
fn set_update_mode_preserves_held_version_and_reads_snapshot() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::updates::write_settings(
        home.path(),
        &rushdino_common::updates::UpdateSettings {
            mode: Some(rushdino_common::updates::UpdateMode::Auto),
            held_version: Some("1.4.2".to_owned()),
            ..Default::default()
        },
    )
    .unwrap();

    let snapshot = super::set_update_mode_at(
        home.path(),
        rushdino_common::updates::UpdateMode::Download,
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        snapshot.mode,
        Some(rushdino_common::updates::UpdateMode::Download)
    );
    assert_eq!(snapshot.held_version.as_deref(), Some("1.4.2"));
    assert_eq!(
        rushdino_common::updates::read_settings(home.path())
            .unwrap()
            .held_version
            .as_deref(),
        Some("1.4.2")
    );
}

#[tokio::test]
async fn retry_refuses_with_conflict_on_interrupted_install_and_clears_failure_when_idle() {
    let home = tempfile::tempdir().unwrap();
    let updates_dir = rushdino_common::updates::directory(home.path()).unwrap();
    std::fs::write(
        updates_dir.join("installing.json"),
        r#"{"version":"1.5.0","phase":"validating"}"#,
    )
    .unwrap();
    std::fs::write(
        updates_dir.join("failure.json"),
        r#"{"version":"1.5.0","message":"health check failed","at":"2026-12-02T00:00:00Z"}"#,
    )
    .unwrap();

    let err = super::retry_update_at(home.path(), true, true)
        .await
        .unwrap_err();
    assert!(
        matches!(err, rushdino_common::AppError::Conflict(_)),
        "expected Conflict, got {err:?}"
    );
    // Retrying never removes `installing.json` or runs destructive rollback.
    assert!(updates_dir.join("installing.json").exists());
    assert!(updates_dir.join("failure.json").exists());

    std::fs::remove_file(updates_dir.join("installing.json")).unwrap();
    let snapshot = super::retry_update_at(home.path(), true, true)
        .await
        .unwrap();
    assert!(!updates_dir.join("failure.json").exists());
    assert!(snapshot.apply_requested);
}

#[tokio::test]
async fn a_drained_stop_closes_admission_and_waits_for_running_work() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let safety = rushdino_agent::safety::Safety::load(pool.clone(), 3)
        .await
        .unwrap();
    let bg = rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));
    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'running', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let finish = {
        let pool = pool.clone();
        async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            sqlx::query(
                "UPDATE dream_runs SET status = 'completed', finished_at = 'later' WHERE id = 'dream'",
            )
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    let started = std::time::Instant::now();
    let (left, ()) = tokio::join!(
        super::drain_with(
            &pool,
            &bg,
            &safety.maintenance,
            std::time::Duration::from_secs(10),
            std::time::Duration::from_millis(20),
        ),
        finish,
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(started.elapsed() >= std::time::Duration::from_millis(150));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    // No new turn starts while the server waits to stop.
    assert!(safety.maintenance.maintenance());
}

#[tokio::test]
async fn a_drained_stop_gives_up_at_its_limit_and_no_limit_stops_at_once() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let safety = rushdino_agent::safety::Safety::load(pool.clone(), 3)
        .await
        .unwrap();
    let bg = rushdino_agent::background_processes::BackgroundProcesses::new(home.path().join("bg"));
    sqlx::query(
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'running', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Unset: a desktop quitting its own server does not wait, and admission stays open.
    let left = super::drain_with(
        &pool,
        &bg,
        &safety.maintenance,
        std::time::Duration::ZERO,
        std::time::Duration::from_millis(20),
    )
    .await;
    assert!(left.is_empty());
    assert!(!safety.maintenance.maintenance());

    let left = super::drain_with(
        &pool,
        &bg,
        &safety.maintenance,
        std::time::Duration::from_millis(100),
        std::time::Duration::from_millis(20),
    )
    .await;
    assert_eq!(left, vec!["dream_run".to_owned()]);
}
