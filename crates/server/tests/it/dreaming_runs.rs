//! Scheduled maintenance is provider-free and undoable. The production API never starts it.
use crate::support::tool_llm::ToolHarness;
use rushdino_server::run_dream_for_tests;
use serde_json::json;

#[tokio::test]
async fn maintenance_is_local_and_undo_survives_the_next_run() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let pool = h.state.pool();
    let fresh = run_dream_for_tests(&h.state).await.unwrap();
    assert_eq!(fresh.status, "skipped", "{fresh:?}");
    assert_eq!(fresh.trigger, "schedule");

    for (id, owner, scope) in [
        ("a", "writer", "general"),
        ("b", "writer", "general"),
        ("c", "reviewer", "general"),
        ("d", "writer", "space:one"),
    ] {
        sqlx::query(
            "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
            VALUES(?1,?2,?3,'private details','fixture','now')",
        )
        .bind(id)
        .bind(owner)
        .bind(scope)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    let run = run_dream_for_tests(&h.state).await.unwrap();
    assert_eq!(run.status, "completed", "{run:?}");
    assert_eq!((run.operations, run.tokens, run.observations), (1, 0, 0));
    let journal = h.api.get("/api/dreams/journal").await;
    assert!(!journal.to_string().contains("private details"));
    let change = &journal["changes"][0];
    assert_eq!(change["detail"]["lessonId"], "b");
    let undone = h
        .api
        .post(
            &format!(
                "/api/dreams/journal/{}/undo",
                change["id"].as_str().unwrap()
            ),
            json!({"reason":"wrong"}),
        )
        .await;
    assert_eq!(undone["status"], "undone");
    let next = run_dream_for_tests(&h.state).await.unwrap();
    assert_eq!(next.status, "skipped", "{next:?}");
    let active: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM memory_lessons WHERE removed_at IS NULL")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(active, 4);
    assert!(h.requests.lock().unwrap().is_empty());
    let (status, _) = h
        .api
        .call(reqwest::Method::POST, "/api/dreams", Some(json!({})))
        .await;
    assert_eq!(status, 405);
    assert_eq!(h.api.get("/api/dreams").await["runs"][0]["id"], next.id);
    h.stop().await;
}

async fn lesson(h: &ToolHarness, id: &str, scope: &str, content: &str) {
    sqlx::query(
        "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
         VALUES(?1,'writer',?2,?3,'fixture','now')",
    )
    .bind(id)
    .bind(scope)
    .bind(content)
    .execute(h.state.pool().as_ref())
    .await
    .unwrap();
}

#[tokio::test]
async fn same_bot_recalls_only_the_bound_space_after_cleanup() {
    use rushdino_agent::memory::unified::{search, turn_scopes};
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let pool = h.state.pool();
    sqlx::query(
        "INSERT INTO space_bindings(mission_id,folder,space_id)
         VALUES ('m1','/tmp/one','one'),('m2','/tmp/two','two')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    lesson(&h, "a", "space:one", "launch Monday").await;
    lesson(&h, "b", "space:one", "launch Monday").await;
    lesson(&h, "c", "space:two", "launch Friday").await;
    assert_eq!(run_dream_for_tests(&h.state).await.unwrap().operations, 1);
    for (mission, expected) in [("m1", "launch Monday"), ("m2", "launch Friday")] {
        let scopes = turn_scopes(&pool, "writer", Some(mission), "", true).await;
        let items = search(&pool, &scopes, "launch", 10).await.unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].content, expected);
    }
    h.stop().await;
}

async fn clean_repeated_note(h: &ToolHarness) -> (String, String) {
    let body = "Retain the original delivery instructions. ".repeat(9);
    lesson(h, "note", "general", &format!("{body}\n\n{body}")).await;
    let run = run_dream_for_tests(&h.state).await.unwrap();
    assert_eq!(run.operations, 1, "{run:?}");
    let journal = h.api.get("/api/dreams/journal").await;
    let change = &journal["changes"][0];
    assert_eq!(change["operation"], "rephrase");
    assert_eq!(change["detail"]["lessonId"], "note");
    assert!(!journal.to_string().contains("delivery instructions"));
    let id = change["id"].as_str().unwrap();
    (body, format!("/api/dreams/journal/{id}/undo"))
}

async fn note(h: &ToolHarness) -> (String, i64) {
    sqlx::query_as("SELECT content,version FROM memory_items WHERE kind='lesson' AND id='note'")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap()
}

#[tokio::test]
async fn undo_restores_the_entire_repeated_note() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let (body, undo) = clean_repeated_note(&h).await;
    assert_eq!(note(&h).await, (body.clone(), 2));
    let result = h.api.post(&undo, json!({"reason":"wrong"})).await;
    assert_eq!(result["status"], "undone");
    assert_eq!(note(&h).await, (format!("{body}\n\n{body}"), 3));
    h.stop().await;
}

#[tokio::test]
async fn cleanup_preserves_conflicting_operator_instructions() {
    use rushdino_agent::pinned_instructions::{NewPin, PinnedInstructions, DEFAULT_BUDGET_CHARS};
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let pins = PinnedInstructions::new(h.state.pool(), DEFAULT_BUDGET_CHARS);
    for (attribute, text) in [
        ("reply_language", "Always reply in English."),
        ("language_preference", "Never reply in English."),
    ] {
        pins.create(NewPin {
            text: text.into(),
            attribute: attribute.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    let before = pins.active().await.unwrap();
    assert_eq!(before.len(), 2);
    clean_repeated_note(&h).await;
    assert_eq!(pins.active().await.unwrap(), before);
    h.stop().await;
}

#[tokio::test]
async fn user_edit_during_next_cleanup_prevents_stale_undo() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let (_, undo) = clean_repeated_note(&h).await;
    let pool = h.state.pool();
    let edit = sqlx::query(
        "UPDATE memory_lessons SET content='Updated by operator', version=version+1,
         updated_at='later' WHERE id='note' AND version=2",
    )
    .execute(pool.as_ref());
    let (edited, run) = tokio::join!(edit, run_dream_for_tests(&h.state));
    assert_eq!(edited.unwrap().rows_affected(), 1);
    assert_eq!(run.unwrap().status, "skipped");
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &undo,
            Some(json!({"reason":"wrong"})),
        )
        .await;
    assert_eq!(status, 409);
    assert_eq!(note(&h).await, ("Updated by operator".into(), 3));
    assert_eq!(
        h.api.get("/api/dreams/journal").await["changes"][0]["status"],
        "applied"
    );
    h.stop().await;
}

#[tokio::test]
async fn restart_preserves_cleaned_note_and_undo_history() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let (body, undo) = clean_repeated_note(&h).await;
    h.stop().await;
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    assert_eq!(note(&h).await, (body.clone(), 2));
    let result = h.api.post(&undo, json!({"reason":"wrong"})).await;
    assert_eq!(result["status"], "undone");
    assert_eq!(
        run_dream_for_tests(&h.state).await.unwrap().status,
        "skipped"
    );
    assert_eq!(note(&h).await, (format!("{body}\n\n{body}"), 3));
    h.stop().await;
}
