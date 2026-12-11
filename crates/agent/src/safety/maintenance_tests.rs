use super::MaintenanceAdmission;

#[tokio::test]
async fn maintenance_closes_admission_without_cancelling_existing_work() {
    let admission = MaintenanceAdmission::default();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let active = tokio::spawn(async move {
        let _ = started_tx.send(());
        tokio::task::yield_now().await;
        42
    });
    started_rx.await.unwrap();
    admission.set_maintenance(true).await;
    assert!(admission.maintenance());
    assert!(admission.admit(|| Ok(())).await.is_err());
    assert_eq!(active.await.unwrap(), 42);
    admission.set_maintenance(false).await;
    assert!(admission.admit(|| Ok(())).await.is_ok());
}

#[tokio::test]
async fn an_expired_lease_cannot_release_a_newer_lease() {
    let admission = MaintenanceAdmission::default();
    let old = admission.begin_maintenance().await;
    let current = admission.begin_maintenance().await;
    assert!(!admission.release_maintenance(old).await);
    assert!(admission.maintenance());
    assert!(admission.release_maintenance(current).await);
    assert!(!admission.maintenance());
}

#[tokio::test]
async fn closing_admission_orders_before_waiting_starts() {
    let admission = MaintenanceAdmission::default();
    let lock = admission.admission.lock().await;
    let mut closing = Box::pin(admission.begin_maintenance());
    assert!(futures::poll!(&mut closing).is_pending());
    let mut starting = Box::pin(admission.admit(|| Ok(())));
    assert!(futures::poll!(&mut starting).is_pending());
    drop(lock);
    closing.await;
    assert!(starting.await.is_err());
}
