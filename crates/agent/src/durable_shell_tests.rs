use crate::{caller::Caller, caller_tokens::CallerTokens, durable_shell::DurableShellStore};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn failed_recovery_revokes_a_restored_capability_without_a_reattached_waiter() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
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
