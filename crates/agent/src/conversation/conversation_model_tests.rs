use super::*;

#[tokio::test]
async fn canonical_model_identity_keeps_legacy_summary_cursor() {
    let pool = Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let manager = ConversationManager::new(pool.clone());
    manager
        .create_agent_conversation_with_id("legacy-agent", "Agent")
        .await
        .unwrap();
    for (id, role) in [
        ("old-user", "user"),
        ("old-answer", "assistant"),
        ("kept-user", "user"),
        ("kept-answer", "assistant"),
    ] {
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?,'legacy-agent',?,?,?)")
            .bind(id)
            .bind(role)
            .bind(id)
            .bind(Utc::now().to_rfc3339())
            .execute(pool.as_ref())
            .await
            .unwrap();
    }
    sqlx::query("UPDATE conversations SET context_model='model-a',context_start_id='kept-user',context_summary='Earlier agreed decisions' WHERE id='legacy-agent'")
        .execute(pool.as_ref())
        .await
        .unwrap();

    let proposed = manager
        .context_messages_for_compaction("legacy-agent", "openai/model-a")
        .await
        .unwrap();
    assert!(proposed[0].content.contains("Earlier agreed decisions"));
    let loaded = manager
        .context_messages("legacy-agent", "openai/model-a")
        .await
        .unwrap();
    assert_eq!(loaded.len(), 4);
    assert!(loaded[0].content.contains("Earlier agreed decisions"));
    assert_eq!(loaded[2].id, "kept-user");
}
