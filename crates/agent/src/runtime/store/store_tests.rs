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
