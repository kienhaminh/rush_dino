use super::active_work;

#[tokio::test]
async fn readiness_counts_running_dreams_and_ignores_completed_runs() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();

    assert!(active_work(&pool).await.unwrap().is_empty());

    sqlx::query(
        "INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'running', 'now')",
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
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO update_maintenance (singleton,generation,expires_at) VALUES (1,1,unixepoch()+60)").execute(&pool).await.unwrap();
    let start = "INSERT INTO dream_runs (id,scope,trigger,status,started_at) VALUES ('dream','global','manual','running','now')";
    let error = sqlx::query(start).execute(&pool).await.unwrap_err();
    assert!(error.to_string().contains("update_maintenance"), "{error}");
    sqlx::query("UPDATE update_maintenance SET expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(start).execute(&pool).await.unwrap();
    assert_eq!(super::active_work(&pool).await.unwrap(), ["dream_run"]);
}
