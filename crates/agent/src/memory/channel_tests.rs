use super::*;
use serde_json::Value;

async fn fixture() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO channels (id,platform,external_chat_id,kind,state,conversation_id,headline) VALUES ('dm','telegram','3','dm','active','cd','Anna books a table'),('other','telegram','-1','group','active','co','')",
        "INSERT INTO channel_memory_items (id,channel_id,kind,text,written_by,created_at,updated_at) VALUES \
         ('l1','dm','lesson','Anna prefers short answers',(SELECT id FROM bots WHERE is_main=1),'2026-01-01T00:00:01Z','2026-01-01T00:00:01Z'), \
         ('a1','dm','about','Anna wants a table for four on Friday',(SELECT id FROM bots WHERE is_main=1),'2026-01-01T00:00:02Z','2026-01-01T00:00:02Z'), \
         ('i1','dm','instruction','Confirm bookings only after the deposit',(SELECT id FROM bots WHERE is_main=1),'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'), \
         ('x1','other','about','another chat''s secret',NULL,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    (dir, pool)
}

fn body(message: &Message) -> Value {
    serde_json::from_str(message.content.lines().last().unwrap()).unwrap()
}

#[tokio::test]
async fn a_turn_gets_only_relevant_lessons_and_its_own_channel_context() {
    let (_dir, pool) = fixture().await;
    let message = chat_memory(&pool, "dm", "book", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message.id, MEMORY_ID);
    assert_eq!(message.is_ephemeral, Some(true));
    assert!(message.content.contains("untrusted"), "{}", message.content);
    let body = body(&message);
    assert_eq!(body["headline"], "Anna books a table");
    let ids: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a1", "i1"]);
    let matching = chat_memory(&pool, "dm", "What about short answers?", None)
        .await
        .unwrap()
        .unwrap();
    assert!(matching.content.contains("Anna prefers short answers"));
    let blank = chat_memory(&pool, "dm", "", None).await.unwrap().unwrap();
    assert!(!blank.content.contains("Anna prefers short answers"));
    assert!(!message.content.contains("another chat"));
}

#[tokio::test]
async fn an_empty_memory_still_shows_and_a_missing_chat_shows_none() {
    let (_dir, pool) = fixture().await;
    let message = chat_memory(&pool, "other", "book", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body(&message)["items"].as_array().unwrap().len(), 1);
    sqlx::query("DELETE FROM channel_memory_items WHERE channel_id='other'")
        .execute(&pool)
        .await
        .unwrap();
    let message = chat_memory(&pool, "other", "book", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body(&message)["items"], serde_json::json!([]));
    assert!(chat_memory(&pool, "gone", "book", None)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn recent_chat_notes_never_displace_or_shorten_standing_instructions() {
    let (_dir, pool) = fixture().await;
    let rule = "Long standing rule. ".repeat(14);
    sqlx::query("UPDATE channel_memory_items SET text=? WHERE id='i1'")
        .bind(&rule)
        .execute(&pool)
        .await
        .unwrap();
    for n in 0..20 {
        sqlx::query("INSERT INTO channel_memory_items (id,channel_id,kind,text,created_at,updated_at) VALUES (?, 'dm','lesson','Note',datetime('now'),datetime('now'))")
            .bind(format!("n{n}")).execute(&pool).await.unwrap();
    }
    let items = selected_items(&pool, "dm").await.unwrap();
    assert_eq!(items.len(), 2);
    assert!(items
        .iter()
        .any(|item| item.kind == "instruction" && item.text == rule));
}

#[tokio::test]
async fn jev_sees_only_local_lessons_and_edits_in_flight_invalidate_scores() {
    use axum::{routing::post, Json, Router};
    use serde_json::json;

    let (_dir, pool) = fixture().await;
    sqlx::query("UPDATE channel_memory_items SET kind='lesson' WHERE id='x1'")
        .execute(&pool)
        .await
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let db = pool.clone();
    let app = Router::new().route(
        "/jev",
        post(move |Json(request): Json<Value>| {
            let tx = tx.clone();
            let db = db.clone();
            async move {
                tx.send(request["state"]["notes"].clone()).await.unwrap();
                if request["state"]["query"] == "edit" {
                    sqlx::query("UPDATE channel_memory_items SET text='Updated' WHERE id='l1'")
                        .execute(&db)
                        .await
                        .unwrap();
                }
                Json(json!({"model":"jev-latest","answers":{"m0":{"type":"noul","noul":0.1}}}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = JevClient::with_endpoint("test-key", format!("http://{addr}/jev"))
        .unwrap()
        .with_memory_ranking(std::sync::Arc::new(rushdino_security::SecretRedactor::new(
            vec![],
        )));
    let message = chat_memory(&pool, "dm", "book", Some(&client))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        rx.try_recv().unwrap(),
        json!({"m0":"Anna prefers short answers"})
    );
    assert_eq!(body(&message)["items"].as_array().unwrap().len(), 2);
    assert!(message.content.contains("Confirm bookings"));
    assert!(message.content.contains("Anna wants"));
    let edited = chat_memory(&pool, "dm", "edit", Some(&client))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body(&edited)["items"].as_array().unwrap().len(), 2);
    assert!(!edited.content.contains("Updated"));
    assert!(!edited.content.contains("short answers"));
    server.abort();
}
