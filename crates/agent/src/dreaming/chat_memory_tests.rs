use serde_json::json;
use sqlx::SqlitePool;

use super::*;

async fn fixture() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO bots (id, slug) VALUES ('dddddddd-dddd-4ddd-8ddd-dddddddddddd', 'sales')",
        "INSERT INTO channels (id,platform,external_chat_id,kind,state,conversation_id) VALUES \
         ('vip','telegram','-1','group','active','cv'),('small','telegram','-2','group','active','cs')",
        "INSERT INTO channel_seats (channel_id,bot_id,role) VALUES ('vip','dddddddd-dddd-4ddd-8ddd-dddddddddddd','lead')",
        "INSERT INTO channel_messages (id,channel_id,direction,text,state) VALUES \
         ('op1','vip','in','reply in English','routed'),('op2','vip','in','and keep it short','routed')",
        "INSERT INTO channel_memory_items (id,channel_id,kind,text,source_message_id,written_by,created_at,updated_at) VALUES \
         ('a1','vip','about','Anna wants four chairs',NULL,'dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T10:00:00Z','2026-12-01T10:00:00Z'), \
         ('a2','vip','about','Anna needs 4 chairs by Friday',NULL,'dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T11:00:00Z','2026-12-01T11:00:00Z'), \
         ('d1','vip','decided','Chairs ship Thursday',NULL,'dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T12:00:00Z','2026-12-01T12:00:00Z'), \
         ('i1','vip','instruction','Reply in English','op1','dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T09:00:00Z','2026-12-01T09:00:00Z'), \
         ('i2','vip','instruction','Keep answers short','op2','dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T09:30:00Z','2026-12-01T09:30:00Z'), \
         ('o1','vip','open','When do the chairs ship?',NULL,'dddddddd-dddd-4ddd-8ddd-dddddddddddd','2026-12-01T10:30:00Z','2026-12-01T10:30:00Z'), \
         ('s1','small','about','Two items only',NULL,NULL,'2026-12-01T10:00:00Z','2026-12-01T10:00:00Z')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    (dir, pool)
}

fn reply(changes: serde_json::Value) -> Reply {
    serde_json::from_value(json!({ "changes": changes })).unwrap()
}

/// The model sees short ids in memory order: about a1 a2, decided d1, instruction i1 i2, open o1.
fn short(items: &[Item], id: &str) -> String {
    format!(
        "i{}",
        items.iter().position(|item| item.id == id).unwrap() + 1
    )
}

#[tokio::test]
async fn a_tidy_merges_rewrites_and_retires_and_keeps_instructions_sourced() {
    let (_dir, pool) = fixture().await;
    assert!(has_pending(&pool).await.unwrap());
    // The two-item chat is too small to need tidying.
    assert_eq!(
        pending(&pool, 10).await.unwrap(),
        [(
            "vip".to_owned(),
            Some("dddddddd-dddd-4ddd-8ddd-dddddddddddd".to_owned())
        )]
    );
    let items = items_of(&pool, "vip").await.unwrap();
    let input: serde_json::Value = serde_json::from_str(&prompt_input(&items)).unwrap();
    assert_eq!(input["items"][0]["id"], "i1");
    assert_eq!(input["items"][0]["text"], "Anna wants four chairs");
    assert!(
        !prompt_input(&items).contains("op1"),
        "sources stay out of the prompt"
    );

    let changes = plan(
        &items,
        reply(json!([
            { "op": "merge", "ids": [short(&items, "a2"), short(&items, "a1")],
              "text": "Anna needs four chairs\nby Friday" },
            { "op": "merge", "ids": [short(&items, "i2"), short(&items, "i1")],
              "text": "Reply in short English" },
            { "op": "retire", "id": short(&items, "o1") },
            { "op": "rewrite", "id": short(&items, "d1"), "text": "Chairs ship on Thursday" },
        ])),
    )
    .unwrap();
    assert_eq!(
        changes[0],
        Change::Merge {
            keep: "a1".into(),
            drop: vec!["a2".into()],
            text: "Anna needs four chairs by Friday".into(),
            source_message_id: None,
        }
    );
    assert_eq!(
        changes[1],
        Change::Merge {
            keep: "i1".into(),
            drop: vec!["i2".into()],
            text: "Reply in short English".into(),
            source_message_id: Some("op2".into()),
        }
    );
    assert!(apply(&pool, "vip", &items, &changes).await.unwrap());
    let after: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT id, text, source_message_id FROM channel_memory_items WHERE channel_id='vip' ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        after,
        [
            ("a1".into(), "Anna needs four chairs by Friday".into(), None),
            ("d1".into(), "Chairs ship on Thursday".into(), None),
            (
                "i1".into(),
                "Reply in short English".into(),
                Some("op2".into())
            ),
        ]
    );
    // Tidied: nothing is pending until a bot changes the memory again.
    assert!(pending(&pool, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_tidy_that_breaks_a_rule_is_dropped_whole() {
    let (_dir, pool) = fixture().await;
    let items = items_of(&pool, "vip").await.unwrap();
    let (a1, a2, d1, i1) = (
        short(&items, "a1"),
        short(&items, "a2"),
        short(&items, "d1"),
        short(&items, "i1"),
    );
    for changes in [
        json!([{ "op": "retire", "id": i1 }]),
        json!([{ "op": "merge", "ids": [a1, d1], "text": "mixed kinds" }]),
        json!([{ "op": "merge", "ids": [a1], "text": "alone" }]),
        json!([{ "op": "rewrite", "id": a1, "text": "x" }, { "op": "retire", "id": a1 }]),
        json!([{ "op": "rewrite", "id": "i99", "text": "unknown" }]),
        json!([{ "op": "rewrite", "id": a2, "text": "y".repeat(ITEM_MAX_CHARS + 1) }]),
        json!([{ "op": "rewrite", "id": a2, "text": " \n " }]),
    ] {
        assert!(plan(&items, reply(changes.clone())).is_err(), "{changes}");
    }
    assert!(serde_json::from_value::<Reply>(
        json!({ "changes": [{ "op": "add", "text": "new fact" }] })
    )
    .is_err());
    assert!(serde_json::from_value::<Reply>(json!({ "changes": [], "extra": 1 })).is_err());
}

#[tokio::test]
async fn a_memory_a_bot_changed_meanwhile_is_left_for_the_next_dream() {
    let (_dir, pool) = fixture().await;
    let items = items_of(&pool, "vip").await.unwrap();
    let changes = plan(
        &items,
        reply(json!([{ "op": "retire", "id": short(&items, "o1") }])),
    )
    .unwrap();
    sqlx::query("UPDATE channel_memory_items SET text='When do they ship? Ask again', updated_at='2026-12-02T10:00:00Z' WHERE id='o1'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!apply(&pool, "vip", &items, &changes).await.unwrap());
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_memory_items WHERE id='o1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 1);
    assert!(has_pending(&pool).await.unwrap());
    // An empty tidy still marks the memory tidied; a later bot change makes it pending again.
    let items = items_of(&pool, "vip").await.unwrap();
    assert!(apply(&pool, "vip", &items, &[]).await.unwrap());
    assert!(!has_pending(&pool).await.unwrap());
    sqlx::query("UPDATE channel_memory_items SET updated_at=?1 WHERE id='d1'")
        .bind((chrono::Utc::now() + chrono::Duration::seconds(5)).to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    assert!(has_pending(&pool).await.unwrap());
}
