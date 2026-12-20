use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;

const PEER: &str = "6f1c2a4e-0b7d-4c55-9a3e-2d8f61b0c7a1";

async fn pool() -> SqlitePool {
    let pool = rushdino_common::test_db::memory_pool()
        .await
        .expect("test database");
    sqlx::query("INSERT INTO bots (id, display_name, slug) VALUES (?1, 'Trợ lý Nguyễn', 'tro-ly')")
        .bind(PEER)
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn main_id(pool: &SqlitePool) -> String {
    rushdino_common::bot_identity::main_id(pool).await.unwrap()
}

async fn conversation(pool: &SqlitePool, id: &str, kind: &str, source: &str) {
    sqlx::query(
        "INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at) \
         VALUES (?1, ?1, ?2, 'local', ?3, '2026-12-01T00:00:00+00:00', '2026-12-01T00:00:00+00:00')",
    )
    .bind(id)
    .bind(kind)
    .bind(source)
    .execute(pool)
    .await
    .unwrap();
}

async fn message(pool: &SqlitePool, chat: &str, id: &str, role: &str, at: &str) {
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES (?1, ?2, ?3, ?1, ?4)",
    )
    .bind(id)
    .bind(chat)
    .bind(role)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
}

fn parse(line: &str) -> Value {
    assert!(line.ends_with('\n'), "{line}");
    assert_eq!(line.matches('\n').count(), 1, "one line per chat: {line}");
    serde_json::from_str(line).unwrap()
}

#[tokio::test]
async fn conversations_belong_to_the_bot_their_id_names() {
    let pool = pool().await;
    let main = main_id(&pool).await;
    let bots = Bots::load(&pool).await.unwrap();
    let peer = Some(PEER.to_owned());
    let cases = [
        ("desktop", "user", "desktop", Some(main.clone())),
        ("2b0c1f4e-session", "user", "session", Some(main.clone())),
        ("channel-42", "user", "channel", Some(main.clone())),
        (
            &format!("desktop-peer:{PEER}"),
            "user",
            "desktop_peer",
            peer.clone(),
        ),
        (&format!("inbox-{PEER}"), "agent", "agent", peer.clone()),
        (
            &format!("inbox-{PEER}@channel-42"),
            "agent",
            "agent",
            peer.clone(),
        ),
        (
            &format!("telegram-dm:{PEER}:1:2"),
            "user",
            "telegram_dm",
            peer.clone(),
        ),
        (PEER, "agent", "agent", peer.clone()),
        // A slug in an id names the same bot, and `main` names Main.
        ("inbox-tro-ly", "agent", "agent", peer.clone()),
        ("inbox-main@trigger-7", "agent", "agent", Some(main.clone())),
        // A bot that is gone still owns its lanes.
        (
            "inbox-gone-bot",
            "agent",
            "agent",
            Some("gone-bot".to_owned()),
        ),
        ("run-1", "agent", "agent", None),
        ("dream-review", "agent", "agent", None),
    ];
    for (id, kind, source, expected) in cases {
        assert_eq!(bots.bot_of(id, kind, source), expected, "{id}");
    }
}

#[test]
fn a_range_takes_rfc_3339_ends_in_order() {
    let filter = Filter::new(
        Some("bot".into()),
        Some("2026-12-01T07:00:00+07:00"),
        Some(" 2026-12-02T00:00:00Z "),
    )
    .unwrap();
    assert_eq!(filter.since.as_deref(), Some("2026-12-01T00:00:00.000Z"));
    assert_eq!(filter.until.as_deref(), Some("2026-12-02T00:00:00.000Z"));
    assert_eq!(
        Filter::new(None, Some(""), None).unwrap(),
        Filter::default()
    );
    for (since, until) in [
        (Some("2026-12-01"), None),
        (Some("2026-12-02T00:00:00Z"), Some("2026-12-01T00:00:00Z")),
        (Some("2026-12-01T00:00:00Z"), Some("2026-12-01T00:00:00Z")),
    ] {
        assert!(
            matches!(
                Filter::new(None, since, until),
                Err(AppError::Validation(_))
            ),
            "{since:?} {until:?}"
        );
    }
}

#[tokio::test]
async fn a_chat_line_holds_only_what_happened_in_the_range() {
    let pool = pool().await;
    let main = main_id(&pool).await;
    conversation(&pool, "desktop", "user", "desktop").await;
    // Stored times use both offsets; the range compares instants.
    message(
        &pool,
        "desktop",
        "before",
        "user",
        "2026-11-30T23:59:59+00:00",
    )
    .await;
    message(
        &pool,
        "desktop",
        "ask",
        "user",
        "2026-12-01T08:00:00.5+00:00",
    )
    .await;
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, tool_calls, thinking, created_at) \
         VALUES ('answer', 'desktop', 'assistant', '', ?1, 'Đọc tệp trước.', '2026-12-01T08:00:01Z')",
    )
    .bind(json!([{"id": "call-1", "name": "read", "arguments": {"path": "a.md"}}]).to_string())
    .execute(&pool)
    .await
    .unwrap();
    message(&pool, "desktop", "call-1", "tool", "2026-12-01T08:00:02Z").await;
    message(&pool, "desktop", "later", "user", "2026-12-03T00:00:00Z").await;
    sqlx::query(
        "INSERT INTO trace_message_links (message_id, trace_id, conversation_id, created_at) \
         VALUES ('answer', 'trace-1', 'desktop', '2026-12-01T08:00:01Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (id, at) in [
        ("run-old", "2026-11-30T23:00:00Z"),
        ("run-1", "2026-12-01T08:00:00Z"),
    ] {
        sqlx::query(
            "INSERT INTO runtime_runs (id, kind, state, conversation_id, title, input_text, \
             output_text, provider, model, trace_id, created_at, updated_at) \
             VALUES (?1, 'chat', 'completed', 'desktop', 'Chat', 'ask', 'done', 'openai', \
             'gpt', 'trace-1', ?2, ?2)",
        )
        .bind(id)
        .bind(at)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO runtime_run_events (id, run_id, event_type, state, tool_name, created_at) \
             VALUES (?1 || '-tool', ?1, 'tool_started', 'running', 'read', ?2)",
        )
        .bind(id)
        .bind(at)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO tool_invocations (id, tool_call_id, conversation_id, agent_id, provider, \
         model, selection_source, tool_name, status, task_excerpt, arguments_excerpt, \
         result_excerpt, judge_status, relevance, arguments_alignment, usefulness, judge_model, \
         created_at) VALUES ('inv-1', 'call-1', 'desktop', ?1, 'openai', 'gpt', 'model', 'read', \
         'succeeded', 'ask', '{\"path\":\"a.md\"}', 'text', 'evaluated', 0.9, 1.0, 0.75, \
         'jev-latest', '2026-12-01T08:00:01Z')",
    )
    .bind(&main)
    .execute(&pool)
    .await
    .unwrap();

    let filter = Filter::new(
        None,
        Some("2026-12-01T00:00:00Z"),
        Some("2026-12-02T00:00:00+00:00"),
    )
    .unwrap();
    let bots = Bots::load(&pool).await.unwrap();
    let chats = chats(&pool, &filter, &bots).await.unwrap();
    assert_eq!(chats.len(), 1);
    let line = parse(&line(&pool, &chats[0], &filter, &bots).await.unwrap());

    assert_eq!(line["version"], FORMAT_VERSION);
    assert_eq!(line["conversation"]["id"], "desktop");
    assert_eq!(line["bot"]["id"], main.as_str());
    let ids: Vec<&str> = line["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["ask", "answer", "call-1"]);
    let answer = &line["messages"][1];
    assert_eq!(answer["toolCalls"][0]["arguments"]["path"], "a.md");
    assert_eq!(answer["thinking"], "Đọc tệp trước.");
    assert_eq!(answer["traceId"], "trace-1");
    assert_eq!(line["messages"][2]["toolCallId"], "call-1");
    assert!(line["messages"][0].get("toolCallId").is_none());

    let runs = line["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["id"], "run-1");
    assert_eq!(runs[0]["output"], "done");
    assert_eq!(runs[0]["events"][0]["type"], "tool_started");
    assert_eq!(runs[0]["events"][0]["tool"], "read");

    let call = &line["toolCalls"][0];
    assert_eq!(call["toolCallId"], "call-1");
    assert_eq!(call["judge"]["status"], "evaluated");
    assert_eq!(call["judge"]["usefulness"], 0.75);
}

#[tokio::test]
async fn chats_come_in_order_of_activity_and_a_bot_keeps_its_own() {
    let pool = pool().await;
    let peer_home = format!("desktop-peer:{PEER}");
    let lane = format!("inbox-{PEER}@channel-9");
    conversation(&pool, "desktop", "user", "desktop").await;
    conversation(&pool, &peer_home, "user", "desktop_peer").await;
    conversation(&pool, &lane, "agent", "agent").await;
    conversation(&pool, "quiet", "user", "desktop_peer").await;
    message(&pool, "desktop", "m1", "user", "2026-12-01T09:00:00Z").await;
    message(&pool, &peer_home, "m2", "user", "2026-12-01T08:00:00Z").await;
    message(&pool, &lane, "m3", "user", "2026-12-01T10:00:00Z").await;
    let bots = Bots::load(&pool).await.unwrap();

    let all: Vec<String> = chats(&pool, &Filter::default(), &bots)
        .await
        .unwrap()
        .into_iter()
        .map(|chat| chat.id)
        .collect();
    assert_eq!(all, [peer_home.clone(), "desktop".to_owned(), lane.clone()]);

    let mine = Filter {
        bot: Some(PEER.to_owned()),
        ..Filter::default()
    };
    let peer: Vec<String> = chats(&pool, &mine, &bots)
        .await
        .unwrap()
        .into_iter()
        .map(|chat| chat.id)
        .collect();
    assert_eq!(peer, [peer_home, lane]);
    let chat = &chats(&pool, &mine, &bots).await.unwrap()[0];
    let line = parse(&line(&pool, chat, &mine, &bots).await.unwrap());
    assert_eq!(line["bot"], json!({"id": PEER, "name": "Trợ lý Nguyễn"}));
}
