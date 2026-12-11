use std::collections::HashSet;

use chrono::{TimeZone, Utc};
use sqlx::SqlitePool;

use super::*;
use crate::channels::{list_channels, ChannelPlatformRegistry};

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO bots (id, display_name) VALUES ('sales', 'Sales'), ('research', 'Researcher')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip'), \
                ('other', 'telegram', '-200', 'group', 'Other', 'active', 'channel-other'), \
                ('new', 'telegram', '-300', 'group', 'New', 'pending', 'channel-new')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', 'sales', 'lead'), ('vip', 'research', 'member'), ('new', 'sales', 'observer')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    (dir, pool)
}

async fn out(
    pool: &SqlitePool,
    id: &str,
    state: &str,
    source: &str,
    error: Option<&str>,
    at: &str,
) {
    sqlx::query(
        "INSERT INTO channel_messages (id, channel_id, direction, bot_id, text, state, error, source_ref, created_at, updated_at) \
         VALUES (?1, 'vip', 'out', 'sales', 'SECRET-CONTENT', ?2, ?3, ?4, ?5, ?5)",
    )
    .bind(id)
    .bind(state)
    .bind(error)
    .bind(source)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
async fn agent_message(
    pool: &SqlitePool,
    id: &str,
    from: &str,
    to: &str,
    kind: &str,
    state: &str,
    root: &str,
    reply_to: Option<&str>,
    failure: Option<&str>,
    at: &str,
) {
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, kind, state, root_chat_conversation_id, \
          reply_to_message_id, failure_reason, created_at) \
         VALUES (?1, ?2, ?3, 'SECRET-CONTENT\nmore', ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(kind)
    .bind(state)
    .bind(root)
    .bind(reply_to)
    .bind(failure)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
}

async fn task(
    pool: &SqlitePool,
    id: &str,
    title: &str,
    origin: Option<&str>,
    assignee: Option<&str>,
    status: &str,
    at: &str,
) {
    sqlx::query(
        "INSERT INTO bot_tasks (id, title, status, assigned_agent, created_by, origin_channel_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, 'sales', ?5, ?6, ?6)",
    )
    .bind(id)
    .bind(title)
    .bind(status)
    .bind(assignee)
    .bind(origin)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
}

#[test]
fn failures_read_as_fixed_labels_and_unknown_text_never_echoes() {
    for (raw, code) in [
        ("Telegram API rate limit exceeded (429).", "rate_limited"),
        ("Telegram API returned HTTP 429.", "rate_limited"),
        ("provider rate_limited error (HTTP 429)", "rate_limited"),
        ("Telegram API connection failed. Check network access and try again.", "unreachable"),
        ("Telegram API request failed. Check network access and try again.", "unreachable"),
        ("Telegram API returned transient error 503.", "unavailable"),
        ("Telegram API returned HTTP 502.", "unavailable"),
        ("Telegram API returned error 403.", "not_allowed"),
        ("Telegram API returned error 400.", "message_refused"),
        ("Telegram rejected the bot token. Check or replace the token.", "account_rejected"),
        ("provider rejected error (HTTP 400)", "provider_refused"),
        ("bot 'sales' has no Telegram account", "no_account"),
        ("no adapter for platform discord", "no_account"),
        ("the sending bot no longer exists", "bot_removed"),
        ("channel is paused", "chat_inactive"),
        ("interrupted before delivery was confirmed", "interrupted"),
        ("provider timeout error", "timed_out"),
        ("assignment blocked to stop a loop: sales and research already traded 4 consecutive messages", "loop_stopped"),
        ("reached the per-run tool-call limit", "work_limit"),
    ] {
        assert_eq!(friendly_error(raw).0, code, "{raw}");
    }
    let (code, label) = friendly_error("Weird failure: token sk-live-1234 leaked at /Users/x");
    assert_eq!((code, label), ("failed", "Something went wrong"));
    assert_eq!(friendly_error("").1, "Something went wrong");
}

#[tokio::test]
async fn activity_lists_what_the_bots_did_newest_first_without_message_text() {
    let (_dir, pool) = pool().await;
    out(
        &pool,
        "o-sent",
        "sent",
        "agent_message:a1",
        None,
        "2026-12-01T10:00:01Z",
    )
    .await;
    out(
        &pool,
        "o-fail",
        "failed",
        "notification:n1",
        Some("Telegram API rate limit exceeded (429)."),
        "2026-12-01T10:00:02Z",
    )
    .await;
    out(
        &pool,
        "o-post",
        "sent",
        "tool:t1",
        None,
        "2026-12-01T10:00:03Z",
    )
    .await;
    // Not activity: nothing to say, a retry still pending, and an incoming message.
    out(
        &pool,
        "o-skip",
        "skipped",
        "agent_message:a2",
        None,
        "2026-12-01T10:00:09Z",
    )
    .await;
    out(
        &pool,
        "o-retry",
        "pending",
        "agent_message:a3",
        Some("rate limited"),
        "2026-12-01T10:00:09Z",
    )
    .await;
    sqlx::query(
        "INSERT INTO channel_messages (id, channel_id, direction, sender_user_id, text, state, created_at, updated_at) \
         VALUES ('in-1', 'vip', 'in', '5', 'hello', 'routed', '2026-12-01T10:00:09Z', '2026-12-01T10:00:09Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // The chat's own inbox message and final answer are not peer activity.
    agent_message(
        &pool,
        "m-in",
        "channel:vip",
        "sales",
        "request",
        "processed",
        "channel-vip",
        None,
        None,
        "2026-12-01T10:00:08Z",
    )
    .await;
    agent_message(
        &pool,
        "m-final",
        "sales",
        "channel:vip",
        "deliverable",
        "processed",
        "channel-vip",
        Some("m-in"),
        None,
        "2026-12-01T10:00:08Z",
    )
    .await;
    // Mixed timestamp styles inside one second order by instant, not as strings.
    agent_message(
        &pool,
        "m-ask",
        "sales",
        "research",
        "question",
        "processed",
        "channel-vip",
        None,
        None,
        "2026-12-01T10:00:04Z",
    )
    .await;
    agent_message(
        &pool,
        "m-answer",
        "research",
        "sales",
        "deliverable",
        "processed",
        "channel-vip",
        Some("m-ask"),
        None,
        "2026-12-01T10:00:04.500+00:00",
    )
    .await;
    agent_message(
        &pool,
        "m-failed",
        "sales",
        "research",
        "request",
        "failed",
        "channel-vip",
        None,
        Some("provider rate_limited error (HTTP 429)"),
        "2026-12-01T10:00:05Z",
    )
    .await;
    agent_message(
        &pool,
        "m-elsewhere",
        "sales",
        "research",
        "question",
        "processed",
        "channel-other",
        None,
        None,
        "2026-12-01T10:00:09Z",
    )
    .await;

    task(
        &pool,
        "t-vip",
        "Quote for Anna",
        Some("vip"),
        Some("research"),
        "in_progress",
        "2026-12-01T10:00:06Z",
    )
    .await;
    task(
        &pool,
        "t-office",
        "Office work",
        None,
        None,
        "backlog",
        "2026-12-01T10:00:09Z",
    )
    .await;

    let items = channel_activity(&pool, "vip", 50).await.unwrap();
    let rows: Vec<(&str, &str, &str)> = items
        .iter()
        .map(|item| (item.id.as_str(), item.bot_name.as_str(), item.text.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("task:t-vip", "Sales", "started a task for Researcher"),
            ("peer:m-failed", "Sales", "asked Researcher for help"),
            ("peer:m-answer", "Researcher", "answered Sales"),
            ("peer:m-ask", "Sales", "asked Researcher a question"),
            ("out:o-post", "Sales", "posted a message in the chat"),
            ("out:o-fail", "Sales", "couldn't send a reply"),
            ("out:o-sent", "Sales", "replied in the chat"),
        ]
    );
    let failed = &items[1];
    assert!(failed.failed);
    assert_eq!(failed.error, Some("Too many requests"));
    assert_eq!(items[5].error_code, Some("rate_limited"));
    assert_eq!(items[0].task_title.as_deref(), Some("Quote for Anna"));
    assert_eq!(items[0].peer_bot_id.as_deref(), Some("research"));
    assert!(items.iter().all(|item| item.at.ends_with('Z')));
    let json = serde_json::to_string(&items).unwrap();
    assert!(!json.contains("SECRET-CONTENT"), "{json}");
    assert!(!json.contains("429"), "{json}");

    assert_eq!(channel_activity(&pool, "vip", 2).await.unwrap().len(), 2);
    assert!(matches!(
        channel_activity(&pool, "missing", 10).await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn needs_you_follows_the_attention_rule_and_comes_before_started_tasks() {
    let (_dir, pool) = pool().await;
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap();
    // Still pending, however old.
    agent_message(
        &pool,
        "q-pending",
        "sales",
        "main",
        "question",
        "pending",
        "channel-vip",
        None,
        None,
        "2026-11-01T10:00:00Z",
    )
    .await;
    // Handled by Main, but sent within the last day.
    agent_message(
        &pool,
        "b-recent",
        "research",
        "main",
        "blocker",
        "processed",
        "channel-vip",
        None,
        None,
        "2026-12-04T09:00:00Z",
    )
    .await;
    // Handled and older than a day.
    agent_message(
        &pool,
        "r-old",
        "research",
        "main",
        "review_request",
        "processed",
        "channel-vip",
        None,
        None,
        "2026-12-02T09:00:00Z",
    )
    .await;
    // Not an attention kind, and another channel.
    agent_message(
        &pool,
        "req",
        "sales",
        "research",
        "request",
        "pending",
        "channel-vip",
        None,
        None,
        "2026-12-04T11:00:00Z",
    )
    .await;
    agent_message(
        &pool,
        "q-other",
        "sales",
        "main",
        "question",
        "pending",
        "channel-other",
        None,
        None,
        "2026-12-04T11:00:00Z",
    )
    .await;

    task(
        &pool,
        "t-old",
        "First task",
        Some("vip"),
        Some("research"),
        "done",
        "2026-12-01T10:00:00Z",
    )
    .await;
    task(
        &pool,
        "t-new",
        "Second task",
        Some("vip"),
        None,
        "blocked",
        "2026-12-03T10:00:00Z",
    )
    .await;
    task(
        &pool,
        "t-other",
        "Elsewhere",
        Some("other"),
        None,
        "backlog",
        "2026-12-03T10:00:00Z",
    )
    .await;

    let questions = [
        PendingQuestion {
            request_id: "in-1".to_owned(),
            conversation_id: "inbox-research@channel-vip".to_owned(),
            title: "Which\ndate works?".to_owned(),
            created_at: "2026-12-04T11:30:00Z".to_owned(),
        },
        PendingQuestion {
            request_id: "in-2".to_owned(),
            conversation_id: "channel-other".to_owned(),
            title: "Not this chat".to_owned(),
            created_at: "2026-12-04T11:30:00Z".to_owned(),
        },
    ];
    let items = channel_work(&pool, "vip", &questions, now).await.unwrap();
    let rows: Vec<(&str, &str, &str, bool)> = items
        .iter()
        .map(|item| {
            (
                item.id.as_str(),
                item.kind.as_str(),
                item.status.as_str(),
                item.needs_you,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("input:in-1", "question", "needs_you", true),
            ("msg:b-recent", "blocker", "needs_you", true),
            ("msg:q-pending", "question", "needs_you", true),
            ("task:t-new", "task", "blocked", false),
            ("task:t-old", "task", "done", false),
        ]
    );
    assert_eq!(items[0].bot_id.as_deref(), Some("research"));
    assert_eq!(items[0].title, "Which date works?");
    assert_eq!(items[0].request_id.as_deref(), Some("in-1"));
    assert_eq!(items[1].title, "SECRET-CONTENT");
    assert_eq!(items[4].bot_name.as_deref(), Some("Researcher"));
}

#[tokio::test]
async fn people_lists_the_operator_first_then_who_wrote_with_platform_roles() {
    let (_dir, pool) = pool().await;
    for sql in [
        "INSERT INTO channel_participants (platform, platform_user_id, display_name, username, role) \
         VALUES ('telegram', '5', 'Anna', 'anna', 'staff'), ('telegram', '6', 'Bob', NULL, 'customer'), \
                ('telegram', '9', 'Kien', 'kien', 'customer')",
        "INSERT INTO channel_messages (id, channel_id, direction, sender_user_id, sender_name, text, state, created_at, updated_at) VALUES \
         ('a1', 'vip', 'in', '5', 'Anna', 'x', 'routed', '2026-12-01T10:00:01Z', '2026-12-01T10:00:01Z'), \
         ('a2', 'vip', 'in', '5', 'Anna', 'x', 'routed', '2026-12-01T10:00:02Z', '2026-12-01T10:00:02Z'), \
         ('b1', 'vip', 'in', '6', 'Bob', 'x', 'routed', '2026-12-01T10:00:03Z', '2026-12-01T10:00:03Z'), \
         ('k1', 'vip', 'in', '9', 'Kien', 'x', 'routed', '2026-12-01T10:00:00Z', '2026-12-01T10:00:00Z'), \
         ('c1', 'other', 'in', '7', 'Carol', 'x', 'routed', '2026-12-01T10:00:04Z', '2026-12-01T10:00:04Z')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let operators: HashSet<String> = ["9".to_owned(), "42".to_owned()].into();
    let people = channel_people(&pool, "vip", &operators).await.unwrap();
    let rows: Vec<(&str, &str, &str, i64)> = people
        .iter()
        .map(|person| {
            (
                person.platform_user_id.as_str(),
                person.display_name.as_str(),
                person.role.as_str(),
                person.message_count,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("9", "Kien", "operator", 1),
            ("42", "", "operator", 0),
            ("6", "Bob", "customer", 1),
            ("5", "Anna", "staff", 2),
        ]
    );
    assert!(people[0].is_operator && people[1].is_operator && !people[2].is_operator);
}

#[tokio::test]
async fn the_channel_view_carries_the_summary_and_held_count() {
    let (_dir, pool) = pool().await;
    sqlx::query(
        "INSERT INTO channel_messages (id, channel_id, direction, sender_user_id, text, state, error, created_at, updated_at) VALUES \
         ('h1', 'new', 'in', '5', 'hi', 'held', 'channel is pending', '2026-12-01T10:00:01Z', '2026-12-01T10:00:01Z'), \
         ('h2', 'new', 'in', '5', 'again', 'held', 'channel is pending', '2026-12-01T10:00:02Z', '2026-12-01T10:00:02Z'), \
         ('r1', 'new', 'in', '5', 'routed', 'routed', NULL, '2026-12-01T10:00:03Z', '2026-12-01T10:00:03Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE channels SET headline = 'Delivery date', summary = 'Anna wants Friday.', \
         summary_updated_at = '2026-12-01T10:00:00Z' WHERE id = 'vip'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let views = list_channels(&pool, &ChannelPlatformRegistry::new())
        .await
        .unwrap();
    assert!(views.iter().all(|view| view.id != "other"));
    let new = views.iter().find(|view| view.id == "new").unwrap();
    assert_eq!(new.held_count, 2);
    assert_eq!(new.headline, "");
    let vip = views.iter().find(|view| view.id == "vip").unwrap();
    assert_eq!(vip.held_count, 0);
    assert_eq!(vip.headline, "Delivery date");
    assert_eq!(vip.summary, "Anna wants Friday.");
    assert_eq!(
        vip.summary_updated_at.as_deref(),
        Some("2026-12-01T10:00:00Z")
    );
}
