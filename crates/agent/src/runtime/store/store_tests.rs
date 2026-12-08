use super::*;
use rushdino_common::db::run_migrations;
use sqlx::SqlitePool;

#[tokio::test]
async fn insert_run_persists_trace_id() {
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    run_migrations(&pool).await.expect("migrations");
    let store = RunStore::new(Arc::new(pool));

    let trace_id = Uuid::new_v4().to_string();

    let record = NewRunRecord {
        id: Uuid::new_v4().to_string(),
        kind: RunKind::Assistant,
        state: RunState::Queued,
        origin: RunOriginMetadata::default(),
        session_id: Some("session-test".to_owned()),
        conversation_id: Some("conv-test".to_owned()),
        title: "Test Run".to_owned(),
        input_text: Some("test input".to_owned()),
        provider: "openai".to_owned(),
        model: "gpt-5".to_owned(),
        fallback_profile_id: None,
        queue_position: None,
        policy: RunPolicySnapshot::default(),
        trace_id: Some(trace_id.clone()),
        parent_session_id: None,
        parent_run_id: None,
        selected_skills: vec![],
    };

    let snapshot = store.insert_run(record).await.expect("insert run");
    assert_eq!(snapshot.trace_id, Some(trace_id));
}

#[tokio::test]
async fn a_plan_is_kept_on_a_live_run_and_frozen_once_it_ends() {
    use crate::runtime::{current_plan_step, RunPlanStep, RunPlanStepStatus};

    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    run_migrations(&pool).await.expect("migrations");
    let store = RunStore::new(Arc::new(pool));
    let run = store
        .insert_run(NewRunRecord {
            id: Uuid::new_v4().to_string(),
            kind: RunKind::Assistant,
            state: RunState::Running,
            origin: RunOriginMetadata::default(),
            session_id: Some("session-test".to_owned()),
            conversation_id: Some("conv-test".to_owned()),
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
    assert!(run.plan.is_empty());

    let step = |title: &str, status| RunPlanStep {
        title: title.to_owned(),
        status,
    };
    let plan = vec![
        step("Read the code", RunPlanStepStatus::Done),
        step("Fix the bug", RunPlanStepStatus::InProgress),
    ];
    assert!(store.set_plan(&run.id, &plan).await.unwrap());
    let stored = store.get_run(&run.id).await.unwrap();
    assert_eq!(stored.plan, plan);
    assert_eq!(current_plan_step(&stored.plan), Some("Fix the bug"));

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
    assert!(
        !store.set_plan(&run.id, &[]).await.unwrap(),
        "a finished run keeps its plan"
    );
    assert_eq!(store.get_run(&run.id).await.unwrap().plan, plan);
}
