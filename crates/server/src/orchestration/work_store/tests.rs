#[path = "budget_tests.rs"]
mod ledger_tests;

use super::*;
use chrono::{Duration, Utc};
use rushdino_common::{orchestration::canonical_digest, PilotBudget};
use serde_json::json;
use tempfile::TempDir;

pub(super) async fn setup(
    limits: PilotBudget,
    request: &str,
) -> (TempDir, SqlitePool, WorkStore, CreateWorkCommand) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("pilot.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let command = CreateWorkCommand {
        schema_version: 1,
        command_id: uuid::Uuid::new_v4().to_string(),
        work_id: format!("work_{}", uuid::Uuid::new_v4()),
        expected_work_version: 0,
        expected_revision_id: None,
        request: request.to_owned(),
        objective: None,
        criteria: vec![],
        workspace_profile_id: "workspace".into(),
        base_ref: "main".into(),
        scope_profile_id: "scope".into(),
        budget_profile_id: "budget".into(),
        conversation_id: None,
    };
    let store = WorkStore::new(pool.clone());
    store
        .create_work(
            "owner-a",
            &command,
            &canonical_digest(&command).unwrap(),
            &json!({"immutable": true}),
            &limits,
            &"a".repeat(40),
        )
        .await
        .unwrap();
    (home, pool, store, command)
}

pub(super) fn budget() -> PilotBudget {
    PilotBudget {
        id: "budget".into(),
        max_attempts: 3,
        max_tokens: 100,
        max_wall_time_seconds: 600,
        max_planning_attempts: 2,
        max_active_processes: 1,
        max_plan_nodes: 8,
        max_output_bytes: 4096,
        max_artifact_bytes: 8192,
        max_cost_usd: Some(1.0),
    }
}

pub(super) fn reservation(
    id: &str,
    planning: bool,
    tokens: u64,
    cost: Option<f64>,
    processes: u32,
) -> ReservationRequest {
    ReservationRequest {
        reservation_id: id.to_owned(),
        kind: if planning { "planning" } else { "probe" }.to_owned(),
        tokens,
        estimated_cost_usd: cost,
        process_slots: processes,
        planning,
        deadline: Utc::now() + Duration::minutes(5),
    }
}

#[tokio::test]
async fn owner_scoped_reads_hide_foreign_work_and_receipts() {
    let (_home, _pool, store, command) = setup(budget(), "implement a small feature").await;
    let digest = canonical_digest(&command).unwrap();
    assert!(store
        .get_work("owner-b", &command.work_id)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .get_receipt("owner-b", &command.work_id, &command.command_id)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .list_events("owner-b", &command.work_id, 0, 20)
        .await
        .unwrap()
        .is_none());
    let foreign = store
        .create_work(
            "owner-b",
            &command,
            &digest,
            &json!({}),
            &budget(),
            &"a".repeat(40),
        )
        .await
        .unwrap_err();
    assert_eq!(foreign.status(), axum::http::StatusCode::NOT_FOUND);
    assert_eq!(
        store
            .lookup_replay("owner-a", &command.work_id, &command.command_id, &digest)
            .await
            .unwrap()
            .unwrap()["replayed"],
        true
    );
}

#[tokio::test]
async fn admission_replay_and_paged_events_keep_stable_receipt_and_cursor() {
    let (_home, _pool, store, command) = setup(budget(), "").await;
    let first = store
        .get_work("owner-a", &command.work_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first["state"], "waiting_for_input");
    assert_eq!(first["reason"], "requirement_missing");
    let deadline =
        chrono::DateTime::parse_from_rfc3339(first["deadline"].as_str().unwrap()).unwrap();
    assert!(deadline > Utc::now());
    assert_eq!(first["budget"]["limits"]["max_wall_time_seconds"], 600);
    let digest = canonical_digest(&command).unwrap();
    let replay = store
        .lookup_replay("owner-a", &command.work_id, &command.command_id, &digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay["replayed"], true);
    let conflict = store
        .lookup_replay(
            "owner-a",
            &command.work_id,
            &command.command_id,
            &"b".repeat(64),
        )
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), "command_content_conflict");
    let page = store
        .list_events("owner-a", &command.work_id, 0, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["nextCursor"], 1);
    let empty = store
        .list_events("owner-a", &command.work_id, 1, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(empty["items"].as_array().unwrap().is_empty());
    assert_eq!(empty["nextCursor"], 1);
}
