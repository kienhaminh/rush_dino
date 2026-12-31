//! Failure mode: a turn that resolves to the wrong Space, or to none.
use super::*;

#[tokio::test]
async fn a_mission_works_in_the_space_the_server_recorded_for_it() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO space_bindings (mission_id, folder) VALUES ('m1','/tmp/a'), ('m2','/tmp/b')",
    )
    .execute(&pool)
    .await
    .unwrap();
    set_space_for_mission(&pool, "m1", Some("repo-1"))
        .await
        .unwrap();

    assert_eq!(
        space_for_mission(&pool, Some("m1"))
            .await
            .unwrap()
            .as_deref(),
        Some("repo-1")
    );
    assert_eq!(
        space_for_mission(&pool, Some("m2"))
            .await
            .unwrap()
            .as_deref(),
        None
    );
    assert_eq!(
        space_for_mission(&pool, Some("chat"))
            .await
            .unwrap()
            .as_deref(),
        None
    );
}

async fn pool_with_space_file() -> SqlitePool {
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
    pool
}

#[tokio::test]
async fn a_space_file_mission_falls_back_to_space_files() {
    let pool = pool_with_space_file().await;

    assert_eq!(
        space_for_mission(&pool, Some("space-file-sf1"))
            .await
            .unwrap()
            .as_deref(),
        Some("sp-doc")
    );
}

#[tokio::test]
async fn space_for_conversation_resolves_inbox_subagent_and_routine_chats() {
    let pool = pool_with_space_file().await;
    sqlx::query(
        "INSERT INTO conversations (id, kind, source, owner_id, title, parent_id, created_at, updated_at) \
         VALUES ('subagent:r1', 'agent', 'subagent:fresh', 'local', 'Sub', 'inbox-scout@conv-sf1', 'now', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, mission_id, root_chat_conversation_id, created_at) \
         VALUES ('msg-routine', 'main', 'main', 'check doc', 'space-file-sf1', 'conv-sf1', '2026-12-03T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO space_bindings (mission_id, folder, space_id) \
         VALUES ('m-alpha', '/tmp/alpha', 'sp-alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, mission_id, root_chat_conversation_id, created_at) \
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
