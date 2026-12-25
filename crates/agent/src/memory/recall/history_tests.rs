use super::*;
use crate::runtime_context::ToolExecutionContext;

fn context(id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        session_id: None,
        conversation_id: Some(id.into()),
        run_id: Some("run".into()),
        delegation_depth: 0,
        turn: crate::caller::TurnAuthority::Agent,
        workspace_override: None,
        space_binding: crate::space_binding::SpaceBinding::None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    }
}

async fn test_pool() -> Arc<SqlitePool> {
    Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

async fn insert_conversation(pool: &SqlitePool, id: &str, kind: &str, source: &str) {
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES (?,?,'2026-09-25T00:00:00Z','2026-09-25T00:00:00Z',?,'local',?)")
        .bind(id)
        .bind(id)
        .bind(kind)
        .bind(source)
        .execute(pool)
        .await
        .unwrap();
}

async fn insert_message(
    pool: &SqlitePool,
    id: &str,
    conversation: &str,
    content: &str,
    created_at: &str,
) {
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)")
        .bind(id)
        .bind(conversation)
        .bind(content)
        .bind(created_at)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn recall_is_read_only_attributed_shared_by_members_and_external_sources_are_scoped() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES ('external-chat','External','2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','user','local','external')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source,parent_id) VALUES ('agent-session','Agent Session','2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','agent','local','agent','desktop')").execute(pool.as_ref()).await.unwrap();
    for (id, conversation, content) in [
        ("m1", "desktop", "Research result desktop"),
        ("m2", "external-chat", "Research result external"),
        ("m3", "agent-session", "Research result internal agent"),
    ] {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,'2026-09-25T00:00:00Z')").bind(id).bind(conversation).bind(content).execute(pool.as_ref()).await.unwrap();
    }
    let tool = HistoryRecall::new(pool.clone());
    let local = tool
        .run(
            &context("desktop"),
            json!({"action":"search","query":"Research result"}),
        )
        .await
        .unwrap();
    let local: Value = serde_json::from_str(&local).unwrap();
    assert_eq!(local["items"].as_array().unwrap().len(), 3);
    assert!(local["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["source"] == "external" && v["messageId"] == "m2"));
    assert!(local["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["source"] == "agent" && v["kind"] == "agent" && v["messageId"] == "m3"));
    let read_agent = tool
        .run(
            &context("desktop"),
            json!({"action":"read","conversationId":"agent-session"}),
        )
        .await
        .unwrap();
    let read_agent: Value = serde_json::from_str(&read_agent).unwrap();
    assert_eq!(read_agent["items"][0]["messageId"], "m3");

    // Memory is shared by every member (ADR 0047): a teammate, delegated or not, recalls the
    // same history from the same conversation, agent sessions included.
    let mut teammate = context("desktop");
    teammate.actor_id = "bronto".into();
    let mut delegated = teammate.clone();
    delegated.delegation_depth = 1;
    for member in [teammate, delegated] {
        let results = tool
            .run(
                &member,
                json!({"action":"search","query":"Research result"}),
            )
            .await
            .unwrap();
        let results: Value = serde_json::from_str(&results).unwrap();
        assert_eq!(results, local);
    }
    let external = tool
        .run(
            &context("external-chat"),
            json!({"action":"search","query":"Research result"}),
        )
        .await
        .unwrap();
    let external: Value = serde_json::from_str(&external).unwrap();
    assert_eq!(external["items"].as_array().unwrap().len(), 1);
    assert!(tool
        .run(
            &context("external-chat"),
            json!({"action":"read","conversationId":"desktop"})
        )
        .await
        .is_err());
    assert!(tool
        .run(
            &context("external-chat"),
            json!({"action":"read","conversationId":"agent-session"})
        )
        .await
        .is_err());
    let page = tool
        .run(
            &context("desktop"),
            json!({"action":"search","query":"Research result","limit":1}),
        )
        .await
        .unwrap();
    let page: Value = serde_json::from_str(&page).unwrap();
    let next = tool
        .run(&context("desktop"), json!({"action":"search","query":"Research result","limit":1,"before":page["nextBefore"]}))
        .await
        .unwrap();
    let next: Value = serde_json::from_str(&next).unwrap();
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_ne!(
        next["items"][0]["messageId"], page["items"][0]["messageId"],
        "equal timestamps must not lose or repeat messages"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 3);
}

#[tokio::test]
async fn search_ranks_older_multi_term_match_ahead_of_newer_weak_match() {
    let pool = test_pool().await;
    insert_message(
        pool.as_ref(),
        "older-complete",
        "desktop",
        "amber violet silver",
        "2026-09-01T00:00:00Z",
    )
    .await;
    insert_message(
        pool.as_ref(),
        "newer-weak",
        "desktop",
        "amber only",
        "2026-10-05T00:00:00Z",
    )
    .await;

    let result = HistoryRecall::new(pool.clone())
        .run(
            &context("desktop"),
            json!({"action":"search","query":"amber violet silver"}),
        )
        .await
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["items"].as_array().unwrap().len(), 2);
    assert_eq!(result["items"][0]["messageId"], "older-complete");
}

#[tokio::test]
async fn search_recalls_vietnamese_text_without_diacritics() {
    let pool = test_pool().await;
    insert_message(
        pool.as_ref(),
        "vietnamese",
        "desktop",
        "Người hùng",
        "2026-09-25T00:00:00Z",
    )
    .await;

    let result = HistoryRecall::new(pool.clone())
        .run(
            &context("desktop"),
            json!({"action":"search","query":"nguoi"}),
        )
        .await
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["items"][0]["messageId"], "vietnamese");
}

#[tokio::test]
async fn search_snippet_keeps_late_match_within_a_bounded_excerpt() {
    let pool = test_pool().await;
    let body = format!("{} late-match", "x".repeat(800));
    insert_message(
        pool.as_ref(),
        "long-message",
        "desktop",
        &body,
        "2026-09-25T00:00:00Z",
    )
    .await;

    let result = HistoryRecall::new(pool.clone())
        .run(
            &context("desktop"),
            json!({"action":"search","query":"late-match"}),
        )
        .await
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    let snippet = result["items"][0]["content"].as_str().unwrap();
    assert!(snippet.contains("late-match"));
    assert!(
        snippet.chars().count() <= 512,
        "snippet had {} chars",
        snippet.chars().count()
    );
    assert_eq!(result["items"][0]["kind"], "user");

    let long_term = "y".repeat(512);
    insert_message(
        pool.as_ref(),
        "max-length-match",
        "desktop",
        &format!("prefix {long_term} suffix"),
        "2026-09-26T00:00:00Z",
    )
    .await;
    let result = HistoryRecall::new(pool.clone())
        .run(
            &context("desktop"),
            json!({"action":"search","query":long_term}),
        )
        .await
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    let snippet = result["items"][0]["content"].as_str().unwrap();
    assert_eq!(result["items"][0]["messageId"], "max-length-match");
    assert!(snippet.contains(&long_term));
    assert!(snippet.chars().count() <= 512);
}

#[tokio::test]
async fn ranked_pages_exhaust_equal_rank_matches_without_duplicates() {
    let pool = test_pool().await;
    for (id, at) in [
        ("page-a", "2026-09-23T00:00:00Z"),
        ("page-b", "2026-09-24T00:00:00Z"),
        ("page-c", "2026-09-25T00:00:00Z"),
    ] {
        insert_message(pool.as_ref(), id, "desktop", "paging marker premium", at).await;
    }
    insert_message(
        pool.as_ref(),
        "weak-newer",
        "desktop",
        "paging only",
        "2026-10-01T00:00:00Z",
    )
    .await;
    let tool = HistoryRecall::new(pool.clone());
    let mut before = Value::Null;
    let mut found = Vec::new();
    for _ in 0..5 {
        let mut args = json!({"action":"search","query":"paging marker premium","limit":1});
        if !before.is_null() {
            args["before"] = before;
        }
        let result = tool.run(&context("desktop"), args).await.unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        let Some(item) = result["items"].as_array().unwrap().first() else {
            break;
        };
        found.push(item["messageId"].as_str().unwrap().to_owned());
        before = result["nextBefore"].clone();
    }
    assert_eq!(found, ["page-c", "page-b", "page-a", "weak-newer"]);
}

#[tokio::test]
async fn search_quotes_fts_syntax_and_rejects_punctuation_only_input() {
    let pool = test_pool().await;
    insert_message(
        pool.as_ref(),
        "syntax-safe",
        "desktop",
        "alpha content",
        "2026-09-25T00:00:00Z",
    )
    .await;
    let tool = HistoryRecall::new(pool.clone());
    let result = tool
        .run(
            &context("desktop"),
            json!({"action":"search","query":"alpha\" OR * NEAR/2"}),
        )
        .await
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["items"][0]["messageId"], "syntax-safe");
    assert!(tool
        .run(
            &context("desktop"),
            json!({"action":"search","query":"... ***"})
        )
        .await
        .is_err());
}

#[tokio::test]
async fn get_reads_entire_long_message_in_unicode_pages_without_widening_authority() {
    let pool = test_pool().await;
    insert_conversation(&pool, "agent-long", "agent", "agent").await;
    insert_conversation(&pool, "external", "user", "external").await;
    let body = format!("{} unique-tail", "Tiếng Việt 🦕 ".repeat(900));
    insert_message(
        &pool,
        "long-evidence",
        "agent-long",
        &body,
        "2026-09-25T00:00:00Z",
    )
    .await;
    let tool = HistoryRecall::new(pool.clone());
    let mut offset = 0;
    let mut reconstructed = String::new();
    loop {
        let result = tool
            .run(
                &context("desktop"),
                json!({
                    "action":"get", "messageId":"long-evidence", "offset":offset
                }),
            )
            .await
            .unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        let item = &result["items"][0];
        assert_eq!(item["conversationId"], "agent-long");
        assert_eq!(item["messageId"], "long-evidence");
        let chunk = item["content"].as_str().unwrap();
        assert!(chunk.chars().count() <= 4000);
        reconstructed.push_str(chunk);
        match result["nextOffset"].as_u64() {
            Some(next) => {
                assert!(next > offset);
                offset = next;
            }
            None => break,
        }
    }
    assert_eq!(reconstructed, body);
    assert!(tool
        .run(
            &context("external"),
            json!({
                "action":"get", "messageId":"long-evidence"
            }),
        )
        .await
        .is_err());
    assert!(tool
        .run(
            &context("desktop"),
            json!({
                "action":"get", "messageId":"long-evidence", "conversationId":"desktop"
            }),
        )
        .await
        .is_err());
}

#[tokio::test]
async fn direct_operator_recall_shares_only_the_bots_paired_surfaces() {
    let pool = test_pool().await;
    for (id, source) in [
        ("desktop-peer:bronto", "desktop_peer"),
        ("telegram-dm:bronto:123:456", "telegram_dm"),
        ("desktop-peer:other", "desktop_peer"),
        ("telegram-dm:other:789:456", "telegram_dm"),
        ("external-chat", "external"),
    ] {
        insert_conversation(&pool, id, "user", source).await;
    }
    insert_conversation(&pool, "agent-private", "agent", "agent").await;
    for (id, conversation, at) in [
        ("home-msg", "desktop-peer:bronto", "2026-09-25T00:00:00Z"),
        (
            "dm-msg",
            "telegram-dm:bronto:123:456",
            "2026-09-24T00:00:00Z",
        ),
        ("other-msg", "desktop-peer:other", "2026-09-23T00:00:00Z"),
        ("agent-msg", "agent-private", "2026-09-22T00:00:00Z"),
    ] {
        insert_message(&pool, id, conversation, "shared marker", at).await;
    }
    let tool = HistoryRecall::new(pool.clone());
    for root in ["desktop-peer:bronto", "telegram-dm:bronto:123:456"] {
        let mut direct = context(root);
        direct.actor_id = "bronto".into();
        direct.operator_chat_id = Some(root.into());
        let result: Value = serde_json::from_str(
            &tool
                .run(&direct, json!({"action":"search","query":"shared marker"}))
                .await
                .unwrap(),
        )
        .unwrap();
        let ids: Vec<_> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["messageId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["home-msg", "dm-msg"]);
        let first: Value = serde_json::from_str(
            &tool
                .run(
                    &direct,
                    json!({"action":"search","query":"shared marker","limit":1}),
                )
                .await
                .unwrap(),
        )
        .unwrap();
        let mut before = first["nextBefore"].clone();
        before.as_object_mut().unwrap().remove("rank");
        let second: Value = serde_json::from_str(
            &tool
                .run(
                    &direct,
                    json!({"action":"search","query":"shared marker","limit":1,"before":before}),
                )
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(second["items"][0]["messageId"], "dm-msg");
        for (conversation, message) in [
            ("desktop-peer:bronto", "home-msg"),
            ("telegram-dm:bronto:123:456", "dm-msg"),
        ] {
            let read: Value = serde_json::from_str(
                &tool
                    .run(
                        &direct,
                        json!({"action":"read","conversationId":conversation}),
                    )
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(read["items"][0]["messageId"], message);
            let get: Value = serde_json::from_str(
                &tool
                    .run(&direct, json!({"action":"get","messageId":message}))
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(get["items"][0]["messageId"], message);
        }
        assert!(tool
            .run(&direct, json!({"action":"get","messageId":"other-msg"}))
            .await
            .is_err());
        assert!(tool
            .run(&direct, json!({"action":"get","messageId":"agent-msg"}))
            .await
            .is_err());
        assert!(tool
            .run(
                &direct,
                json!({"action":"read","conversationId":"desktop-peer:other"})
            )
            .await
            .is_err());
        assert!(tool.run(&direct, json!({"action":"search","query":"shared marker","before":{"createdAt":"2026-09-23T00:00:00Z","messageId":"other-msg"}})).await.is_err());
        let filtered: Value = serde_json::from_str(
            &tool
                .run(
                    &direct,
                    json!({"action":"search","query":"shared marker","source":"telegram_dm"}),
                )
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["items"][0]["messageId"], "dm-msg");
    }
    let mut ordinary = context("telegram-dm:bronto:123:456");
    ordinary.actor_id = "bronto".into();
    assert!(tool
        .run(&ordinary, json!({"action":"get","messageId":"home-msg"}))
        .await
        .is_err());
}

#[tokio::test]
async fn paired_dm_recall_excludes_non_dialogue_on_the_other_surface() {
    let pool = test_pool().await;
    let dm = "telegram-dm:main:123:456";
    insert_conversation(&pool, dm, "user", "telegram_dm").await;
    for (id, conversation, role, content, calls) in [
        (
            "home-visible",
            "desktop",
            "assistant",
            "privateword visible answer",
            None,
        ),
        (
            "home-tool",
            "desktop",
            "tool",
            "privateword secret result",
            None,
        ),
        (
            "home-system",
            "desktop",
            "system",
            "privateword system data",
            None,
        ),
        (
            "home-call",
            "desktop",
            "assistant",
            "privateword call",
            Some("[{\"id\":\"1\"}]"),
        ),
        (
            "home-synthetic",
            "desktop",
            "user",
            "[Started by agent privateword]",
            None,
        ),
        ("dm-tool", dm, "tool", "privateword own tool", None),
    ] {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,tool_calls,created_at) VALUES (?,?,?,?,?,'2026-09-25T00:00:00Z')")
            .bind(id).bind(conversation).bind(role).bind(content).bind(calls)
            .execute(pool.as_ref()).await.unwrap();
    }
    let tool = HistoryRecall::new(pool.clone());
    let mut direct = context(dm);
    direct.operator_chat_id = Some(dm.into());
    let result: Value = serde_json::from_str(
        &tool
            .run(&direct, json!({"action":"search","query":"privateword"}))
            .await
            .unwrap(),
    )
    .unwrap();
    let ids: Vec<_> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["messageId"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"home-visible"));
    assert!(ids.contains(&"dm-tool"));
    let read: Value = serde_json::from_str(
        &tool
            .run(&direct, json!({"action":"read","conversationId":"desktop"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["items"].as_array().unwrap().len(), 1);
    assert_eq!(read["items"][0]["messageId"], "home-visible");
    for id in ["home-tool", "home-system", "home-call", "home-synthetic"] {
        assert!(tool
            .run(&direct, json!({"action":"get","messageId":id}))
            .await
            .is_err());
        assert!(tool.run(&direct, json!({"action":"search","query":"privateword","before":{"createdAt":"2026-09-25T00:00:00Z","messageId":id}})).await.is_err());
    }
    assert!(tool
        .run(&direct, json!({"action":"get","messageId":"dm-tool"}))
        .await
        .is_ok());
    // Main Home retains its broad, unfiltered recall contract.
    let mut home = context("desktop");
    home.operator_chat_id = Some("desktop".into());
    assert!(tool
        .run(&home, json!({"action":"get","messageId":"home-tool"}))
        .await
        .is_ok());
    assert!(tool
        .run(&home, json!({"action":"get","messageId":"dm-tool"}))
        .await
        .is_ok());
    direct.delegation_depth = 1;
    assert!(tool
        .run(&direct, json!({"action":"get","messageId":"dm-tool"}))
        .await
        .is_err());
}
