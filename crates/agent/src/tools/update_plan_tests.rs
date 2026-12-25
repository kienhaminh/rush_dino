use std::sync::Arc;

use rushdino_common::test_db::memory_pool;
use uuid::Uuid;

use super::*;
use crate::runtime::{
    current_plan_step,
    store::{NewRunRecord, RunPatch, RunStore},
    RunKind, RunOriginMetadata, RunPolicySnapshot, RunState,
};

fn step(title: &str, status: RunPlanStepStatus) -> UpdatePlanStep {
    UpdatePlanStep {
        title: title.to_owned(),
        status,
    }
}

fn test_ctx(run_id: Option<&str>) -> ToolContext {
    ToolContext {
        run_id: run_id.map(str::to_owned),
        conversation_id: Some("desktop".to_owned()),
        ..Default::default()
    }
}

#[test]
fn a_plan_keeps_its_steps_in_order_with_tidy_titles() {
    let plan = validate_plan(vec![
        step("  Read   the code ", RunPlanStepStatus::Done),
        step("Fix the bug", RunPlanStepStatus::InProgress),
        step("Run tests", RunPlanStepStatus::Pending),
    ])
    .unwrap();
    assert_eq!(plan[0].title, "Read the code");
    assert_eq!(plan[1].status, RunPlanStepStatus::InProgress);
    assert_eq!(plan.len(), 3);
}

#[test]
fn a_plan_rejects_empty_long_or_doubly_active_steps() {
    assert!(validate_plan(Vec::new()).is_err());
    assert!(validate_plan(vec![step("   ", RunPlanStepStatus::Pending)]).is_err());
    assert!(validate_plan(vec![step(&"x".repeat(81), RunPlanStepStatus::Pending)]).is_err());
    assert!(validate_plan(
        (0..11)
            .map(|i| step(&format!("Step {i}"), RunPlanStepStatus::Pending))
            .collect()
    )
    .is_err());
    assert!(validate_plan(vec![
        step("One", RunPlanStepStatus::InProgress),
        step("Two", RunPlanStepStatus::InProgress),
    ])
    .is_err());
}

#[test]
fn validate_status_text_trims_and_enforces_bounds() {
    assert_eq!(
        validate_status_text("  Đang   kiểm tra\n 3 file cấu hình  ").unwrap(),
        "Đang kiểm tra 3 file cấu hình"
    );
    assert!(validate_status_text("").is_err());
    assert!(validate_status_text("   \n\t ").is_err());
    assert!(validate_status_text(&"a".repeat(MAX_STEP_TITLE_CHARS + 1)).is_err());

    let vi_80 = "ế".repeat(MAX_STEP_TITLE_CHARS);
    assert_eq!(validate_status_text(&vi_80).unwrap(), vi_80);
}

#[tokio::test]
async fn call_updates_active_run_status_and_rejects_missing_both_or_closed_runs() {
    let pool = Arc::new(memory_pool().await.expect("memory db"));
    let store = RunStore::new(pool.clone());
    let run = store
        .insert_run(NewRunRecord {
            id: Uuid::new_v4().to_string(),
            kind: RunKind::Assistant,
            state: RunState::Running,
            origin: RunOriginMetadata::default(),
            session_id: Some("session-test".to_owned()),
            conversation_id: Some("desktop".to_owned()),
            title: "Test Run".to_owned(),
            input_text: Some("test input".to_owned()),
            provider: "openai".to_owned(),
            model: "gpt-5".to_owned(),
            fallback_profile_id: None,
            queue_position: None,
            policy: RunPolicySnapshot::default(),
            trace_id: None,
            parent_session_id: None,
            parent_run_id: None,
            selected_skills: vec![],
        })
        .await
        .expect("insert run");

    let tool = UpdatePlanTool::new(pool.clone());

    assert!(tool
        .call(
            &test_ctx(None),
            UpdatePlanArgs {
                status: Some("Checking logs".into()),
                steps: None,
            },
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdatePlanArgs {
                status: None,
                steps: None,
            },
        )
        .await
        .is_err());
    assert!(tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdatePlanArgs {
                status: Some("Both".into()),
                steps: Some(vec![step("One", RunPlanStepStatus::InProgress)]),
            },
        )
        .await
        .is_err());

    let res1 = tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdatePlanArgs {
                status: Some("  Đang đọc   mã nguồn ".into()),
                steps: None,
            },
        )
        .await
        .expect("first status update");
    let v1: serde_json::Value = serde_json::from_str(&res1).unwrap();
    assert_eq!(v1["status"], "updated");
    assert_eq!(v1["text"], "Đang đọc mã nguồn");

    let snap1 = store.get_run(&run.id).await.unwrap();
    assert_eq!(current_plan_step(&snap1.plan), Some("Đang đọc mã nguồn"));

    store
        .patch_run(
            &run.id,
            RunPatch {
                state: Some(RunState::Completed),
                set_completed_at: true,
                ..RunPatch::default()
            },
        )
        .await
        .unwrap();

    assert!(tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdatePlanArgs {
                status: Some("Late update".into()),
                steps: None,
            },
        )
        .await
        .is_err());
}
