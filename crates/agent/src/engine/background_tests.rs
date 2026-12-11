use super::*;
use rushdino_common::db::run_migrations;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use std::str::FromStr;

async fn make_test_pool() -> Arc<SqlitePool> {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
    run_migrations(&pool).await.unwrap();
    pool
}

struct ParentTitleCase {
    label: &'static str,
    parent_conversation: Option<&'static str>,
    child_id: &'static str,
    child_title: &'static str,
    run_id: &'static str,
    parent_session_id: &'static str,
    parent_run_id: Option<&'static str>,
    expected_title: &'static str,
}

#[tokio::test]
async fn list_background_actions_returns_child_runs_with_their_parent_title() {
    let cases = [
        ParentTitleCase {
            label: "stored parent conversation",
            parent_conversation: Some(
                "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source) \
                 VALUES ('parent-s1', 'Main Investigation', '2026-10-06T12:00:00Z', '2026-10-06T12:00:00Z', 'user', 'local', 'desktop')",
            ),
            child_id: "child-s1",
            child_title: "Specialist Subtask",
            run_id: "run-sub-1",
            parent_session_id: "parent-s1",
            parent_run_id: Some("run-main"),
            expected_title: "Main Investigation",
        },
        ParentTitleCase {
            label: "desktop parent",
            parent_conversation: None,
            child_id: "child-s2",
            child_title: "Child Task",
            run_id: "run-sub-2",
            parent_session_id: rushdino_common::models::DESKTOP_CONVERSATION_ID,
            parent_run_id: None,
            expected_title: "Desktop Chat",
        },
    ];

    for case in cases {
        let label = case.label;
        let pool = make_test_pool().await;
        let runtime = Arc::new(crate::runtime::AgentRuntime::new(pool.clone()));
        if let Some(insert) = case.parent_conversation {
            sqlx::query(insert).execute(pool.as_ref()).await.unwrap();
        }
        let parent_id = case.parent_conversation.map(|_| case.parent_session_id);
        sqlx::query(
            "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source, parent_id) \
             VALUES (?, ?, '2026-10-06T12:01:00Z', '2026-10-06T12:01:00Z', 'agent', 'local', 'agent', ?)",
        )
        .bind(case.child_id)
        .bind(case.child_title)
        .bind(parent_id)
        .execute(pool.as_ref())
        .await
        .unwrap();

        sqlx::query(
            r#"
            INSERT INTO runtime_runs (
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at
            ) VALUES (
              ?1, 'assistant', 'running', 'tool:delegate', ?2, ?2, ?3, 'Task input',
              NULL, 'internal', 'agent', NULL, NULL, NULL,
              'allow', 'not_required', 'unknown', 'workspace', NULL, NULL,
              0, NULL, ?4, ?5, '2026-10-06T12:01:00Z', '2026-10-06T12:01:00Z', NULL, '2026-10-06T12:01:00Z'
            )
            "#,
        )
        .bind(case.run_id)
        .bind(case.child_id)
        .bind(case.child_title)
        .bind(case.parent_session_id)
        .bind(case.parent_run_id)
        .execute(pool.as_ref())
        .await
        .unwrap();

        let actions = list_background_actions_in(pool.as_ref(), runtime.as_ref(), 10)
            .await
            .unwrap();
        assert_eq!(actions.len(), 1, "{label}");
        let action = &actions[0];
        assert_eq!(action.id, case.run_id, "{label}");
        assert_eq!(
            action.parent_session_id.as_deref(),
            Some(case.parent_session_id),
            "{label}"
        );
        assert_eq!(
            action.parent_run_id.as_deref(),
            case.parent_run_id,
            "{label}"
        );
        assert_eq!(
            action.parent_title.as_deref(),
            Some(case.expected_title),
            "{label}"
        );
    }
}
