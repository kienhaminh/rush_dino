use super::*;

#[tokio::test]
async fn canonical_model_identity_keeps_legacy_summary_cursor_and_owner_epoch() {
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
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?,'legacy-agent',?,?,?)").bind(id).bind(role).bind(id).bind(Utc::now().to_rfc3339()).execute(pool.as_ref()).await.unwrap();
    }
    sqlx::query("UPDATE conversations SET context_model='model-a',context_start_id='kept-user',context_summary='Earlier agreed decisions' WHERE id='legacy-agent'").execute(pool.as_ref()).await.unwrap();
    let epochs = crate::epoch::EpochStore::new(pool.clone());
    let epoch = epochs
        .rebind_conversation(
            "legacy-agent",
            crate::epoch::PromptVariant::AgentTurn,
            crate::epoch::EpochSnapshot {
                layers: crate::system_prompt::PromptLayers {
                    l1_static: "Owner prompt".to_owned(),
                    l2_slow: String::new(),
                    l3_fast: String::new(),
                    project_context: String::new(),
                    guidance: String::new(),
                    pinned_instructions: String::new(),
                },
                agents: vec![],
                tool_digest: "owner tools".to_owned(),
            },
        )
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
    assert_eq!(
        epochs
            .conversation_binding("legacy-agent")
            .await
            .unwrap()
            .unwrap()
            .epoch
            .id,
        epoch.id
    );
}
