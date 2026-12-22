//! Failure modes: a turn on a Space mission that does not recall its Space, or a Space
//! recorded for one mission leaking to another.
use super::*;

#[tokio::test]
async fn a_mission_recalls_the_project_the_server_recorded_for_it() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES ('m1','/tmp/a'), ('m2','/tmp/b')",
    )
    .execute(&pool)
    .await
    .unwrap();
    set_project(&pool, "m1", Some("repo-1")).await.unwrap();

    let on_m1 = RecallScopes::for_turn(&pool, "scout", Some("m1")).await;
    assert_eq!(on_m1.keys(), ["general", "project:repo-1", "bot:scout"]);
    let on_m2 = RecallScopes::for_turn(&pool, "scout", Some("m2")).await;
    assert_eq!(on_m2.keys(), ["general", "bot:scout"]);
    let unpinned = RecallScopes::for_turn(&pool, "", Some("chat")).await;
    assert_eq!(unpinned.keys(), ["general"]);
}

#[tokio::test]
async fn a_space_file_mission_falls_back_to_space_files_for_recall() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp-doc', 'Docs', '/tmp/docs')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
         VALUES ('sf1', 'sp-doc', 'spec.md', 'conv-sf1', 'space-file-sf1')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let on_file = RecallScopes::for_turn(&pool, "scout", Some("space-file-sf1")).await;
    assert_eq!(on_file.keys(), ["general", "project:sp-doc", "bot:scout"]);
}

#[tokio::test]
async fn space_for_conversation_resolves_inbox_subagent_and_routine_chats() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp-doc', 'Docs', '/tmp/docs')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
         VALUES ('sf1', 'sp-doc', 'spec.md', 'conv-sf1', 'space-file-sf1')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversations (id, kind, source, owner_id, title, parent_id, created_at, updated_at) \
         VALUES ('subagent:r1', 'agent', 'subagent:fresh', 'local', 'Sub', 'inbox-scout@conv-sf1', 'now', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, mission_id, root_chat_conversation_id, created_at) \
         VALUES ('msg-routine', 'main', 'main', 'check doc', 'space-file-sf1', 'conv-sf1', '2026-12-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder, space_id) \
         VALUES ('m-alpha', '/tmp/alpha', 'sp-alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, mission_id, root_chat_conversation_id, created_at) \
         VALUES ('msg-coder', 'main', 'My Coder', 'work', 'm-alpha', 'desktop', '2026-12-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    for conv in [
        "conv-sf1",
        "inbox-scout@conv-sf1",
        "inbox-my-scout@conv-sf1",
        "subagent:r1",
        "routine:msg-routine",
    ] {
        assert_eq!(
            space_for_conversation(&pool, conv)
                .await
                .unwrap()
                .as_deref(),
            Some("sp-doc"),
            "expected sp-doc for {conv}"
        );
    }
    assert_eq!(
        space_for_conversation(&pool, "inbox-my-coder@desktop")
            .await
            .unwrap()
            .as_deref(),
        Some("sp-alpha")
    );
    assert_eq!(
        space_for_conversation(&pool, "inbox-other@desktop")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        space_for_conversation(&pool, "desktop").await.unwrap(),
        None
    );
}
