use super::{budget, reservation, setup};
use crate::orchestration::work_store::{NoLaunchProof, ReservationSettlement, StoreError};
use chrono::{Duration, Utc};

#[tokio::test]
async fn concurrent_reservations_do_not_oversubscribe_processes() {
    let (_home, pool, store, command) = setup(budget(), "ship the feature").await;
    let left_request = reservation("left", false, 40, Some(0.4), 1);
    let right_request = reservation("right", false, 40, Some(0.4), 1);
    let (left, right) = tokio::join!(
        store.reserve("owner-a", &command.work_id, &left_request),
        store.reserve("owner-a", &command.work_id, &right_request),
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    let error = left.err().or_else(|| right.err()).unwrap();
    assert_eq!(error.code(), "active_process_limit_reached");
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_budget_ledger WHERE owner_id = ? AND work_id = ?",
    )
    .bind("owner-a")
    .bind(&command.work_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn zero_token_probe_reserves_attempt_and_process_slot() {
    let (_home, _pool, store, command) = setup(budget(), "ship the feature").await;
    let mut request = reservation("probe", false, 0, Some(0.0), 1);
    request.kind = "probe".into();
    let item = store
        .reserve("owner-a", &command.work_id, &request)
        .await
        .unwrap();
    assert_eq!(item.tokens_reserved, 0);
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["budget"]["attemptsConsumed"], 1);
    assert_eq!(snapshot["budget"]["tokensReserved"], 0);
    assert_eq!(snapshot["budget"]["activeProcesses"], 1);
}

#[tokio::test]
async fn exact_reservation_replay_does_not_charge_twice_and_changed_body_conflicts() {
    let (_home, _pool, store, command) = setup(budget(), "ship the feature").await;
    let request = reservation("planning-1", true, 30, Some(0.2), 1);
    let first = store
        .reserve("owner-a", &command.work_id, &request)
        .await
        .unwrap();
    assert_eq!(
        store
            .reserve("owner-a", &command.work_id, &request)
            .await
            .unwrap(),
        first
    );
    let mut changed = request.clone();
    changed.tokens = 31;
    let error = store
        .reserve("owner-a", &command.work_id, &changed)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "reservation_content_conflict");
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["budget"]["attemptsConsumed"], 1);
    assert_eq!(snapshot["eventCursor"], 2);
}

#[tokio::test]
async fn unknown_usage_holds_the_process_and_cost_until_reconciliation() {
    let (_home, _pool, store, command) = setup(budget(), "ship the feature").await;
    store
        .reserve(
            "owner-a",
            &command.work_id,
            &reservation("planning-1", true, 50, Some(0.4), 1),
        )
        .await
        .unwrap();
    store
        .settle(
            "owner-a",
            &command.work_id,
            "planning-1",
            ReservationSettlement::Unknown,
        )
        .await
        .unwrap();
    let process_block = store
        .reserve(
            "owner-a",
            &command.work_id,
            &reservation("code-1", false, 10, Some(0.1), 1),
        )
        .await
        .unwrap_err();
    assert_eq!(process_block.code(), "active_process_limit_reached");

    store
        .settle(
            "owner-a",
            &command.work_id,
            "planning-1",
            ReservationSettlement::Finished {
                actual_tokens: Some(35),
                actual_cost_usd: None,
            },
        )
        .await
        .unwrap();
    let cost_block = store
        .reserve(
            "owner-a",
            &command.work_id,
            &reservation("code-1", false, 60, Some(0.1), 0),
        )
        .await
        .unwrap_err();
    assert_eq!(cost_block.code(), "cost_usage_unknown");
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["budget"]["activeProcesses"], 0);
    assert_eq!(snapshot["budget"]["tokensUsedKnown"], 35);
    assert_eq!(snapshot["budget"]["costUnknown"], true);
    assert_eq!(snapshot["budget"]["costUsdReserved"], 0.4);

    store
        .settle(
            "owner-a",
            &command.work_id,
            "planning-1",
            ReservationSettlement::Finished {
                actual_tokens: Some(35),
                actual_cost_usd: Some(0.2),
            },
        )
        .await
        .unwrap();
    let resolved = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved["budget"]["costUnknown"], false);
    assert_eq!(resolved["budget"]["costUsdUsedKnown"], 0.2);
}

#[tokio::test]
async fn no_launch_refunds_resource_holds_but_keeps_attempt_and_planning_counts() {
    let mut limits = budget();
    limits.max_planning_attempts = 1;
    let (_home, _pool, store, command) = setup(limits, "ship the feature").await;
    let request = reservation("planning-1", true, 100, Some(1.0), 1);
    store
        .reserve("owner-a", &command.work_id, &request)
        .await
        .unwrap();
    store
        .settle(
            "owner-a",
            &command.work_id,
            "planning-1",
            ReservationSettlement::NoLaunch {
                proof: NoLaunchProof::SpawnFailureProvedNoChild,
            },
        )
        .await
        .unwrap();
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["budget"]["activeProcesses"], 0);
    assert_eq!(snapshot["budget"]["attemptsConsumed"], 1);
    assert_eq!(snapshot["budget"]["planningAttemptsConsumed"], 1);
    assert_eq!(snapshot["budget"]["tokensReserved"], 0);
    assert_eq!(snapshot["budget"]["costUsdReserved"], 0.0);
    let denied = store
        .reserve(
            "owner-a",
            &command.work_id,
            &reservation("planning-2", true, 1, Some(0.1), 0),
        )
        .await
        .unwrap_err();
    assert_eq!(denied.code(), "planning_attempt_limit_reached");
    let next = store
        .reserve(
            "owner-a",
            &command.work_id,
            &reservation("code-1", false, 100, Some(1.0), 1),
        )
        .await
        .unwrap();
    assert_eq!(next.status, "reserved");
}

#[tokio::test]
async fn persisted_limits_are_immutable_and_expired_waiting_work_gets_an_event() {
    let mut limits = budget();
    limits.max_wall_time_seconds = 1;
    let (_home, pool, store, command) = setup(limits, "ship the feature").await;
    let mutation = sqlx::query(
        "UPDATE orchestration_works SET budget_limits_json = '{}' WHERE owner_id = ? AND work_id = ?",
    )
    .bind("owner-a")
    .bind(&command.work_id)
    .execute(&pool)
    .await;
    assert!(mutation.is_err());
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    store
        .expire_waiting_work("owner-a", &command.work_id)
        .await
        .unwrap();
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["state"], "failed");
    assert_eq!(snapshot["reason"], "budget_exhausted");
    assert_eq!(snapshot["eventCursor"], 2);
    let events = store
        .list_events("owner-a", &command.work_id, 0, 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(events["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn expired_reservation_deadline_is_rejected_without_consuming_attempt() {
    let (_home, _pool, store, command) = setup(budget(), "ship the feature").await;
    let mut request = reservation("expired", false, 1, Some(0.1), 0);
    request.deadline = Utc::now() - Duration::seconds(1);
    let error: StoreError = store
        .reserve("owner-a", &command.work_id, &request)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "deadline_expired");
    let snapshot = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot["budget"]["attemptsConsumed"], 0);
}
