use std::sync::Arc;

use rushdino_common::test_db::memory_pool;
use uuid::Uuid;

use super::*;
use crate::runtime::{
    current_plan_step,
    store::{NewRunRecord, RunPatch, RunStore},
    RunKind, RunOriginMetadata, RunPolicySnapshot, RunState,
};

fn test_ctx(run_id: Option<&str>) -> ToolContext {
    ToolContext {
        run_id: run_id.map(str::to_owned),
        conversation_id: Some("desktop".to_owned()),
        ..Default::default()
    }
}

#[test]
fn validate_status_text_trims_and_enforces_bounds() {
    assert_eq!(
        validate_status_text("  Đang   kiểm tra\n 3 file cấu hình  ").unwrap(),
        "Đang kiểm tra 3 file cấu hình"
    );
    assert!(validate_status_text("").is_err());
    assert!(validate_status_text("   \n\t ").is_err());
    assert!(validate_status_text(&"a".repeat(MAX_STATUS_TEXT_CHARS + 1)).is_err());

    let vi_80 = "ế".repeat(MAX_STATUS_TEXT_CHARS);
    assert_eq!(validate_status_text(&vi_80).unwrap(), vi_80);
}

#[tokio::test]
async fn call_updates_active_run_status_and_rejects_missing_or_closed_runs() {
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

    let tool = UpdateStatusTool::new(pool.clone());

    let missing_run = tool
        .call(
            &test_ctx(None),
            UpdateStatusArgs {
                text: "Checking logs".into(),
            },
        )
        .await;
    assert!(missing_run.is_err());

    let res1 = tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdateStatusArgs {
                text: "  Đang đọc   mã nguồn ".into(),
            },
        )
        .await
        .expect("first status update");
    let v1: serde_json::Value = serde_json::from_str(&res1).unwrap();
    assert_eq!(v1["status"], "updated");
    assert_eq!(v1["text"], "Đang đọc mã nguồn");

    let snap1 = store.get_run(&run.id).await.unwrap();
    assert_eq!(current_plan_step(&snap1.plan), Some("Đang đọc mã nguồn"));

    tool.call(
        &test_ctx(Some(&run.id)),
        UpdateStatusArgs {
            text: "Chạy kiểm thử".into(),
        },
    )
    .await
    .expect("second status update");
    let snap2 = store.get_run(&run.id).await.unwrap();
    assert_eq!(current_plan_step(&snap2.plan), Some("Chạy kiểm thử"));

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

    let finished_res = tool
        .call(
            &test_ctx(Some(&run.id)),
            UpdateStatusArgs {
                text: "Late update".into(),
            },
        )
        .await;
    assert!(finished_res.is_err());
}
