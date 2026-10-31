use super::*;
use crate::tools::bash::{with_tool_execution_context, ToolExecutionContext};

fn context(id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: None,
        conversation_id: Some(id.into()),
        run_id: Some("run".into()),
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn test_pool() -> Arc<SqlitePool> {
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

async fn insert_conversation(
    pool: &SqlitePool,
    id: &str,
    kind: &str,
    source: &str,
    project_id: Option<&str>,
) {
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source,project_id) VALUES (?,?,'2026-09-25T00:00:00Z','2026-09-25T00:00:00Z',?,'local',?,?)")
        .bind(id)
        .bind(id)
        .bind(kind)
        .bind(source)
        .bind(project_id)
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
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES ('telegram-chat','Telegram','2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','user','local','telegram')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_group_bindings (bot_id,chat_id,conversation_id,title,created_at) VALUES (1,2,'telegram-chat','Telegram group','2026-09-25T00:00:00Z')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source,parent_id) VALUES ('agent-session','Agent Session','2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','agent','local','agent','desktop')").execute(pool.as_ref()).await.unwrap();
    for (id, conversation, content) in [
        ("m1", "desktop", "Research result desktop"),
        ("m2", "telegram-chat", "Research result Telegram"),
        ("m3", "agent-session", "Research result internal agent"),
    ] {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,'2026-09-25T00:00:00Z')").bind(id).bind(conversation).bind(content).execute(pool.as_ref()).await.unwrap();
    }
    let tool = ConversationHistoryTool::new(pool.clone());
    let local = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result"})),
    )
    .await
    .unwrap();
    let local: Value = serde_json::from_str(&local).unwrap();
    assert_eq!(local["items"].as_array().unwrap().len(), 3);
    assert!(local["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["source"] == "telegram" && v["messageId"] == "m2"));
    assert!(local["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["source"] == "agent" && v["kind"] == "agent" && v["messageId"] == "m3"));
    let read_agent = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"read","conversationId":"agent-session"})),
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
        let results = with_tool_execution_context(
            member,
            tool.execute(json!({"action":"search","query":"Research result"})),
        )
        .await
        .unwrap();
        let results: Value = serde_json::from_str(&results).unwrap();
        assert_eq!(results, local);
    }
    let external = with_tool_execution_context(
        context("telegram-chat"),
        tool.execute(json!({"action":"search","query":"Research result"})),
    )
    .await
    .unwrap();
    let external: Value = serde_json::from_str(&external).unwrap();
    assert_eq!(external["items"].as_array().unwrap().len(), 1);
    assert!(with_tool_execution_context(
        context("telegram-chat"),
        tool.execute(json!({"action":"read","conversationId":"desktop"}))
    )
    .await
    .is_err());
    assert!(with_tool_execution_context(
        context("telegram-chat"),
        tool.execute(json!({"action":"read","conversationId":"agent-session"}))
    )
    .await
    .is_err());
    let page = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result","limit":1})),
    )
    .await
    .unwrap();
    let page: Value = serde_json::from_str(&page).unwrap();
    let next = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result","limit":1,"before":page["nextBefore"]})),
    ).await.unwrap();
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

    let result = with_tool_execution_context(
        context("desktop"),
        ConversationHistoryTool::new(pool.clone())
            .execute(json!({"action":"search","query":"amber violet silver"})),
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

    let result = with_tool_execution_context(
        context("desktop"),
        ConversationHistoryTool::new(pool.clone())
            .execute(json!({"action":"search","query":"nguoi"})),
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

    let result = with_tool_execution_context(
        context("desktop"),
        ConversationHistoryTool::new(pool.clone())
            .execute(json!({"action":"search","query":"late-match"})),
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
    assert!(result["items"][0].get("projectId").is_some());

    let long_term = "y".repeat(512);
    insert_message(
        pool.as_ref(),
        "max-length-match",
        "desktop",
        &format!("prefix {long_term} suffix"),
        "2026-09-26T00:00:00Z",
    )
    .await;
    let result = with_tool_execution_context(
        context("desktop"),
        ConversationHistoryTool::new(pool.clone())
            .execute(json!({"action":"search","query":long_term})),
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
    let tool = ConversationHistoryTool::new(pool.clone());
    let mut before = Value::Null;
    let mut found = Vec::new();
    for _ in 0..5 {
        let mut args = json!({"action":"search","query":"paging marker premium","limit":1});
        if !before.is_null() {
            args["before"] = before;
        }
        let result = with_tool_execution_context(context("desktop"), tool.execute(args))
            .await
            .unwrap();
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
async fn scope_decides_what_history_every_member_finds() {
    let pool = test_pool().await;
    for project in ["project-a", "project-b"] {
        sqlx::query(
            "INSERT INTO projects (id,name,created_at,updated_at) VALUES (?,?,'now','now')",
        )
        .bind(project)
        .bind(project)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    insert_conversation(
        pool.as_ref(),
        "project-a-chat",
        "user",
        "desktop",
        Some("project-a"),
    )
    .await;
    insert_conversation(
        pool.as_ref(),
        "project-b-chat",
        "user",
        "desktop",
        Some("project-b"),
    )
    .await;
    insert_message(
        pool.as_ref(),
        "in-a",
        "project-a-chat",
        "scope-token",
        "2026-09-24T00:00:00Z",
    )
    .await;
    insert_message(
        pool.as_ref(),
        "in-b",
        "project-b-chat",
        "scope-token",
        "2026-09-25T00:00:00Z",
    )
    .await;

    insert_conversation(pool.as_ref(), "general-chat", "user", "desktop", None).await;
    insert_message(
        pool.as_ref(),
        "in-general",
        "general-chat",
        "scope-token",
        "2026-09-23T00:00:00Z",
    )
    .await;
    let tool = ConversationHistoryTool::new(pool.clone());
    let search_as = |context: ToolExecutionContext, scope: Option<ProjectScope>| {
        let tool = &tool;
        async move {
            let output = crate::project_scope::within(
                scope,
                with_tool_execution_context(
                    context,
                    tool.execute(json!({"action":"search","query":"scope-token"})),
                ),
            )
            .await
            .unwrap();
            let output: Value = serde_json::from_str(&output).unwrap();
            let mut found: Vec<(String, String)> = output["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["messageId"].as_str().unwrap().to_owned(),
                        item["layer"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            found.sort();
            found
        }
    };
    let in_a = Some(ProjectScope::Project("project-a".into()));
    let mut teammate = context("project-a-chat");
    teammate.actor_id = "bronto".into();
    teammate.delegation_depth = 1;
    let expected = vec![
        ("in-a".to_owned(), "project".to_owned()),
        ("in-general".to_owned(), "global".to_owned()),
    ];
    // Scope, not the interface or who asks, decides what is found (ADR 0049): inside Project A,
    // Main and a teammate find A's history and general history, never Project B's.
    assert_eq!(
        search_as(context("project-a-chat"), in_a.clone()).await,
        expected
    );
    assert_eq!(search_as(teammate.clone(), in_a.clone()).await, expected);
    // A teammate delegated into Project A from a general conversation reaches the same.
    let mut delegated = context("general-chat");
    delegated.actor_id = "bronto".into();
    assert_eq!(search_as(delegated, in_a.clone()).await, expected);
    // So does one answering an inbox message that came from a Project A conversation.
    let mut inbox = context("inbox-bronto@project-a-chat");
    inbox.actor_id = "bronto".into();
    assert_eq!(search_as(inbox, in_a.clone()).await, expected);
    for member in [context("project-a-chat"), teammate] {
        assert!(crate::project_scope::within(
            in_a.clone(),
            with_tool_execution_context(
                member,
                tool.execute(json!({"action":"read","conversationId":"project-b-chat"})),
            ),
        )
        .await
        .is_err());
    }

    // Outside any Project the harness finds everything, each item labelled with its layer.
    assert_eq!(
        search_as(context("general-chat"), Some(ProjectScope::Main)).await,
        vec![
            ("in-a".to_owned(), "project".to_owned()),
            ("in-b".to_owned(), "project".to_owned()),
            ("in-general".to_owned(), "global".to_owned()),
        ]
    );
    let named = crate::project_scope::within(
        Some(ProjectScope::Main),
        with_tool_execution_context(
            context("general-chat"),
            tool.execute(json!({"action":"read","conversationId":"project-b-chat"})),
        ),
    )
    .await
    .unwrap();
    let named: Value = serde_json::from_str(&named).unwrap();
    assert_eq!(named["items"][0]["projectName"], "project-b");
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
    let tool = ConversationHistoryTool::new(pool.clone());
    let result = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"alpha\" OR * NEAR/2"})),
    )
    .await
    .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["items"][0]["messageId"], "syntax-safe");
    assert!(with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"... ***"})),
    )
    .await
    .is_err());
}

#[tokio::test]
async fn get_reads_entire_long_message_in_unicode_pages_without_widening_authority() {
    let pool = test_pool().await;
    insert_conversation(&pool, "agent-long", "agent", "agent", None).await;
    insert_conversation(&pool, "external", "user", "telegram", None).await;
    let body = format!("{} unique-tail", "Tiếng Việt 🦕 ".repeat(900));
    insert_message(
        &pool,
        "long-evidence",
        "agent-long",
        &body,
        "2026-09-25T00:00:00Z",
    )
    .await;
    let tool = ConversationHistoryTool::new(pool.clone());
    let mut offset = 0;
    let mut reconstructed = String::new();
    loop {
        let result = with_tool_execution_context(
            context("desktop"),
            tool.execute(json!({
                "action":"get", "messageId":"long-evidence", "offset":offset
            })),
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
    assert!(with_tool_execution_context(
        context("external"),
        tool.execute(json!({
            "action":"get", "messageId":"long-evidence"
        }))
    )
    .await
    .is_err());
    assert!(with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({
            "action":"get", "messageId":"long-evidence", "conversationId":"desktop"
        }))
    )
    .await
    .is_err());
}
