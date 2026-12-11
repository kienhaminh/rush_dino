//! Persistence contract: compact payloads retain the public Message representation
//! across upgrade, new writes and reopen. Rich layouts and absent content stay distinct.
use std::{path::Path, sync::Arc};

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{
    db,
    models::{Message, Role},
    RichContent,
};
use serde_json::json;

#[tokio::test]
async fn history_payloads_store_text_once_and_round_trip_after_upgrade() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    let pool = Arc::new(db::init_pool(&path).await.unwrap());
    let previous = tempfile::tempdir().unwrap();
    for entry in
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations_legacy"))
            .unwrap()
    {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261006143601" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(pool.as_ref())
        .await
        .unwrap();
    let body = format!("storageprobe {}", "Tiếng Việt 🦕 ".repeat(800))
        .trim_end()
        .to_owned();
    let layout = RichContent::from_markdown(
        "**Bold**\n\n[Reference](https://example.com)\n\n```rust\nlet answer = 42;\n```",
    );
    let fixtures = [
        (
            "markdown",
            body.clone(),
            Some(RichContent::from_markdown(body.clone())),
        ),
        (
            "plain",
            body.clone(),
            Some(RichContent::plain_text(body.clone())),
        ),
        ("layout", layout.fallback_text.clone(), Some(layout)),
        ("absent", body.clone(), None),
        (
            "independent",
            body.clone(),
            Some(RichContent::plain_text("A different display fallback")),
        ),
        (
            "empty-blocks",
            body.clone(),
            Some(RichContent {
                fallback_text: body.clone(),
                blocks: vec![],
            }),
        ),
    ];
    let mut expected = Vec::new();
    for (name, content, rich) in &fixtures {
        let mut message = Message::new(format!("old-{name}"), Role::Assistant, content.clone());
        message.rich_content = rich.clone();
        message.thinking = Some("retained reasoning metadata".into());
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,rich_content,thinking,created_at) VALUES (?,'desktop','assistant',?,?,?,?)")
            .bind(&message.id).bind(&message.content)
            .bind(rich.as_ref().map(|value| serde_json::to_string(value).unwrap()))
            .bind(&message.thinking).bind(message.created_at.to_rfc3339())
            .execute(pool.as_ref()).await.unwrap();
        expected.push(message);
    }
    let unknown =
        json!({"fallbackText":body,"blocks":[],"futureField":{"preserve":true}}).to_string();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,rich_content,created_at) VALUES ('future','desktop','assistant',?,?,'2026-10-06T00:00:00Z')")
        .bind(&body).bind(&unknown).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('malformed','Malformed fixture','agent','now','now')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,rich_content,created_at) VALUES ('numeric-block','malformed','assistant','123',?,'2026-10-06T00:00:00Z')")
        .bind(json!({"fallbackText":"123","blocks":[{"type":"formatted_text","format":"markdown","text":123}]}).to_string())
        .execute(pool.as_ref()).await.unwrap();
    db::run_migrations(&pool).await.unwrap();
    assert!(
        ConversationManager::new(pool.clone())
            .get_messages("malformed")
            .await
            .is_err(),
        "migration must not turn an invalid numeric block into string text"
    );
    let stored: Option<String> =
        sqlx::query_scalar("SELECT rich_content FROM messages WHERE id='old-plain'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(
        stored.is_none(),
        "a canonical text payload still stores duplicate text"
    );
    let unknown_after: String =
        sqlx::query_scalar("SELECT rich_content FROM messages WHERE id='future'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(
        unknown_after, unknown,
        "an unknown payload shape must be preserved"
    );
    let manager = ConversationManager::new(pool.clone());
    for (name, content, rich) in &fixtures {
        let mut message = Message::new(format!("new-{name}"), Role::Assistant, content.clone());
        message.rich_content = rich.clone();
        manager.save_message("desktop", &message).await.unwrap();
        expected.push(message);
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT rich_content FROM messages WHERE id='new-plain'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(
        stored.is_none(),
        "new writes must also avoid duplicate text"
    );
    for prefix in ["old", "new"] {
        for (name, _, rich) in &fixtures {
            let id = format!("{prefix}-{name}");
            let (payload, encoding): (Option<String>, String) = sqlx::query_as(
                "SELECT rich_content,rich_content_encoding FROM messages WHERE id=?",
            )
            .bind(&id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
            match *name {
                "plain" | "markdown" => {
                    assert!(payload.is_none(), "{id} retains duplicate text");
                    assert_eq!(
                        encoding,
                        if *name == "plain" {
                            "plain_text"
                        } else {
                            "markdown"
                        }
                    );
                }
                "layout" | "empty-blocks" => {
                    assert_eq!(encoding, "blocks", "{id}");
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(&payload.unwrap()).unwrap(),
                        serde_json::to_value(&rich.as_ref().unwrap().blocks).unwrap(),
                        "{id} must store only the independent blocks"
                    );
                }
                _ => assert_eq!(encoding, "json", "{id}"),
            }
        }
    }
    let hits: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'storageprobe'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(hits, 11);
    pool.close().await;
    let pool = Arc::new(db::open_and_migrate(&path).await.unwrap());
    let actual = ConversationManager::new(pool.clone())
        .get_messages("desktop")
        .await
        .unwrap();
    for message in &expected {
        let found = actual.iter().find(|found| found.id == message.id).unwrap();
        assert_eq!(found.content, message.content, "{}", message.id);
        assert_eq!(found.rich_content, message.rich_content, "{}", message.id);
        assert_eq!(found.thinking, message.thinking, "{}", message.id);
    }
    std::fs::write(Path::new(env!("CARGO_TARGET_TMPDIR")).join("conversation_storage.json"),
        serde_json::to_string_pretty(&json!({"roundTripped": expected.len(), "searchHits": hits, "unknownShapePreserved": true})).unwrap()).unwrap();
    pool.close().await;
}
