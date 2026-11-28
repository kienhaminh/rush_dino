use crate::caller::Caller;
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn a_durable_shell_stops_when_its_build_mission_is_retired() {
    let home = tempfile::tempdir().unwrap();
    let database = home.path().join("data.db");
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&database)
            .await
            .unwrap(),
    );
    let work = tempfile::tempdir().unwrap();
    let work = work.path().canonicalize().unwrap();
    crate::mission_folders::pin(&pool, "durable-m", &work)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','now','now')").execute(&*pool).await.unwrap();
    let caller = Caller {
        actor: "main".into(),
        run: Some("root".into()),
        mission_id: Some("durable-m".into()),
        ..Default::default()
    };
    let spec = serde_json::json!({
        "command": "sleep 3; echo late > late.txt",
        "cwd": work,
        "fence": null,
        "timeout": 30,
    });
    sqlx::query("INSERT INTO durable_shells(id,run_id,caller_json,token_digest,spec_json,checkpoint_json,state,heartbeat) VALUES('shell','root',?,x'00',?,'{}','starting',0)")
        .bind(serde_json::to_string(&caller).unwrap()).bind(spec.to_string()).execute(&*pool).await.unwrap();

    let worker =
        tokio::spawn(async move { crate::durable_shell::run_worker("shell", database).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    crate::mission_folders::retire(&pool, "durable-m")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .expect("the worker kept running after its mission was retired")
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        !work.join("late.txt").exists(),
        "the shell finished its write"
    );
}
