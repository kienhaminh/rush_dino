use std::sync::Arc;

use super::KillSwitch;
use crate::background_processes::{BackgroundProcesses, Launch};

#[tokio::test]
async fn engagement_in_progress_blocks_process_spawn_and_its_side_effects() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let switch = Arc::new(KillSwitch::load(pool.clone()).await.unwrap());
    let processes = BackgroundProcesses::new(home.path().join("processes"));
    let marker = home.path().join("started");
    let transaction = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let engaging = tokio::spawn({
        let switch = switch.clone();
        async move { switch.set(true, "test").await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if switch.admission.try_lock().is_err() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let starting = tokio::spawn({
        let switch = switch.clone();
        let processes = processes.clone();
        let cwd = home.path().to_path_buf();
        let marker = marker.clone();
        async move {
            switch
                .admit(|| {
                    processes.start(Launch {
                        command: format!("touch '{}'", marker.display()),
                        cwd,
                        fence: None,
                        env: vec![],
                        name: None,
                        lifetime: None,
                        owner: None,
                        caller_token: None,
                    })
                })
                .await
        }
    });
    transaction.commit().await.unwrap();
    engaging.await.unwrap().unwrap();
    assert!(starting.await.unwrap().is_err());
    assert!(processes.list(None).is_empty());
    assert!(!marker.exists());
}

#[tokio::test]
async fn maintenance_closes_admission_without_signaling_cancellation() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let switch = KillSwitch::load(pool).await.unwrap();
    let engagements = switch.subscribe_engagements();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let active = tokio::spawn(async move {
        let _ = started_tx.send(());
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        42
    });
    started_rx.await.unwrap();

    switch.set_maintenance(true).await;
    assert!(switch.maintenance());
    assert!(switch.admit(|| Ok(())).await.is_err());
    assert!(switch.serialize_start(|| Ok(())).await.is_err());
    assert_eq!(*engagements.borrow(), None);
    assert_eq!(active.await.unwrap(), 42);

    switch.set_maintenance(false).await;
    assert!(!switch.maintenance());
    assert!(switch.admit(|| Ok(())).await.is_ok());
}

#[tokio::test]
async fn an_expired_maintenance_lease_cannot_release_a_newer_lease() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let switch = KillSwitch::load(pool).await.unwrap();

    let old = switch.begin_maintenance().await;
    let current = switch.begin_maintenance().await;
    assert!(!switch.release_maintenance(old).await);
    assert!(switch.maintenance());
    assert!(switch.release_maintenance(current).await);
    assert!(!switch.maintenance());
}
