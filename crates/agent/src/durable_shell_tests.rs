use crate::{caller::Caller, caller_tokens::CallerTokens, durable_shell::DurableShellStore};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn failed_recovery_revokes_a_restored_capability_without_a_reattached_waiter() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','awaiting_input','test','test','test','now','now')").execute(&*pool).await.unwrap();
    let caller = Caller {
        actor: "main".into(),
        run: Some("root".into()),
        ..Default::default()
    };
    let original = CallerTokens::new();
    let handle = original.issue(caller.clone(), Duration::from_secs(60));
    sqlx::query("INSERT INTO durable_shells(id,run_id,caller_json,token_digest,spec_json,checkpoint_json,state,heartbeat) VALUES('shell','root',?,?,'{\"generation\":0}','{}','running',?)")
        .bind(serde_json::to_string(&caller).unwrap()).bind(Sha256::digest(handle.secret().as_bytes()).to_vec()).bind(chrono::Utc::now().timestamp_millis()).execute(&*pool).await.unwrap();
    let restarted = CallerTokens::new();
    DurableShellStore::restore_tokens(pool.clone(), &restarted)
        .await
        .unwrap();
    assert_eq!(restarted.resolve(handle.secret()), Some(caller));
    sqlx::query("UPDATE runtime_runs SET state='failed' WHERE id='root'")
        .execute(&*pool)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while restarted.resolve(handle.secret()).is_some() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("orphaned restoration must revoke its credential");
}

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
