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

#[tokio::test]
async fn lessons_list_what_the_bots_learned_in_this_chat_once_each_newest_first() {
    let (_dir, pool) = pool().await;
    for sql in [
        // Messages in the chat and in another one.
        "INSERT INTO channel_messages (id, channel_id, direction, text, state) VALUES \
         ('in1', 'vip', 'in', 'hi', 'routed'), ('in2', 'vip', 'in', 'hi', 'routed'), \
         ('in3', 'vip', 'in', 'hi', 'routed'), ('in4', 'vip', 'in', 'hi', 'routed'), \
         ('elsewhere', 'other', 'in', 'hi', 'routed')",
        // Teammates' inbox turns for them, and one of Main's runs.
        "INSERT INTO channel_message_turns (inbound_id, bot_id, agent_message_id) VALUES \
         ('in1', 'sales', 'q1'), ('in2', 'research', 'q2'), ('in3', 'sales', 'q3'), \
         ('elsewhere', 'sales', 'q9')",
        "INSERT INTO runtime_runs (id, kind, state, title, provider, model, created_at, updated_at) \
         VALUES ('r1', 'assistant', 'running', 'Reply', 'test', 'test', '2026-12-04T09:00:00Z', '2026-12-04T09:00:00Z')",
        "INSERT INTO channel_turn_runs (run_id, inbound_id) VALUES ('r1', 'in4')",
        "INSERT INTO bot_personal_lessons (bot_id, lesson, search_text, created_at) VALUES \
         ('sales', 'Pass discount asks to the operator.', 'discount', '2026-12-01T00:00:00Z'), \
         ('research', 'Check the order sheet before answering.', 'order', '2026-12-01T00:00:00Z'), \
         ('main', 'Give the ship date with the day it was confirmed.', 'ship', '2026-12-01T00:00:00Z'), \
         ('sales', 'Learned in another chat.', 'other', '2026-12-01T00:00:00Z')",
        // Two exchanges here taught Sales the same lesson; one taught nothing; the other
        // chat's lesson stays there.
        "INSERT INTO bot_experience_processed (bot_id, request_id, processed_at, lesson) VALUES \
         ('sales', 'inbox:q1', '2026-12-02T10:00:00Z', 'Pass discount asks to the operator.'), \
         ('sales', 'inbox:q3', '2026-12-05T10:00:00Z', 'pass discount asks to the operator.'), \
         ('research', 'inbox:q2', '2026-12-04T10:00:00Z', 'Check the order sheet before answering.'), \
         ('main', 'run:r1', '2026-12-03T10:00:00Z', 'Give the ship date with the day it was confirmed.'), \
         ('research', 'inbox:q1', '2026-12-06T10:00:00Z', NULL), \
         ('sales', 'inbox:q9', '2026-12-07T10:00:00Z', 'Learned in another chat.')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    let lessons = channel_lessons(&pool, "vip", 50).await.unwrap();
    let got: Vec<(&str, &str, &str, &str)> = lessons
        .iter()
        .map(|l| {
            (
                l.bot_id.as_str(),
                l.bot_name.as_str(),
                l.lesson.as_str(),
                l.learned_at.as_str(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                "sales",
                "Sales",
                "Pass discount asks to the operator.",
                "2026-12-05T10:00:00.000Z"
            ),
            (
                "research",
                "Researcher",
                "Check the order sheet before answering.",
                "2026-12-04T10:00:00.000Z"
            ),
            (
                "main",
                "Dino",
                "Give the ship date with the day it was confirmed.",
                "2026-12-03T10:00:00.000Z"
            ),
        ]
    );

    assert_eq!(channel_lessons(&pool, "vip", 1).await.unwrap().len(), 1);
    assert!(channel_lessons(&pool, "new", 10).await.unwrap().is_empty());
    assert!(matches!(
        channel_lessons(&pool, "missing", 10).await,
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
