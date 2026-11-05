use super::load_project_run;

#[tokio::test]
async fn recovered_studio_and_telegram_requests_do_not_trust_legacy_permission_tasks() {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('p','Project','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    for (id, source) in [
        ("studio-origin", "studio"),
        ("telegram-origin", "telegram"),
        ("operator-origin", "desktop"),
    ] {
        sqlx::query("INSERT INTO conversations (id,title,source,created_at,updated_at) VALUES (?,?,?,'now','now')")
            .bind(id).bind(id).bind(source).execute(pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO runtime_runs (id,kind,state,title,provider,model,created_at,updated_at) VALUES (?,'assistant','queued','test','test','test','now','now')")
            .bind(id).execute(pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id) VALUES (?,'p','main','main',?)")
            .bind(id).bind(id).execute(pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,created_at,permission_task) VALUES (?,'main','main','message','now','legacy task')")
            .bind(id).execute(pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES (?,?)")
            .bind(id)
            .bind(id)
            .execute(pool.as_ref())
            .await
            .unwrap();
    }
    for id in ["studio-origin", "telegram-origin"] {
        assert_eq!(
            load_project_run(pool.as_ref(), id)
                .await
                .unwrap()
                .unwrap()
                .permission_task,
            None
        );
        let stored: Option<String> =
            sqlx::query_scalar("SELECT permission_task FROM agent_messages WHERE id=?")
                .bind(id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(stored.as_deref(), Some("legacy task"));
    }
    assert_eq!(
        load_project_run(pool.as_ref(), "operator-origin")
            .await
            .unwrap()
            .unwrap()
            .permission_task
            .as_deref(),
        Some("legacy task")
    );
}
