//! Telegram channel metrics API contract through the production server process.
//! Writes a repeatable response fixture to `$CARGO_TARGET_TMPDIR/channel_metrics.json`.
//!
//! Failure modes this guards:
//! - the endpoint omits HMAC protection, accepts invalid range/offset values, or
//!   returns metrics for an unknown or desktop conversation;
//! - desktop and ignored traffic leak into channel totals, or accepted cooldown
//!   and mentions-only text disappears because no model run was dispatched;
//! - chunk rows inflate logical reply counts, partial sends count as replies,
//!   or notices are mistaken for result replies;
//! - silence is conflated with failure, and pending/retrying/cancelled work is
//!   counted per chunk or incorrectly limited to the selected date range;
//! - conversation kind, participant counts, latest activity, or per-conversation
//!   filtering cross Telegram chat and topic boundaries;
//! - subscription or unknown-model usage is priced as zero, missing cost is
//!   reported as known zero, or known partial cost is discarded;
//! - legacy rows acquire fabricated latency, or latency ends at the first
//!   successful chunk instead of the final result chunk;
//! - model aggregation, local-time buckets, or connection transition counts
//!   disagree with the selected range.

use crate::support;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rushdino_common::{pricing::estimate_cost_micro_usd, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::Path;
use tokio::net::TcpListener;

const API_SECRET: &str = "telegram-channel-metrics-e2e-secret";
const BOT_ID: i64 = 991_234;

fn stamp(now: DateTime<Utc>, seconds_ago: i64) -> String {
    (now - Duration::seconds(seconds_ago)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve local port");
    let port = listener.local_addr().expect("reserved address").port();
    drop(listener);
    port
}

fn write_server_config(home: &Path, port: u16) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize isolated home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.telegram.enabled = false;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    CredentialsConfig {
        api_secret: Some(API_SECRET.to_owned()),
        ..CredentialsConfig::default()
    }
    .save_to_path(&home.join("credentials.toml"))
    .expect("save credentials");
}

async fn insert_conversation(pool: &SqlitePool, id: &str, title: &str, created_at: &str) {
    sqlx::query(
        "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) \
         VALUES (?1,?2,'user','local','telegram',?3,?3)",
    )
    .bind(id)
    .bind(title)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("insert Telegram conversation");
}

#[allow(clippy::too_many_arguments)]
async fn insert_update(
    pool: &SqlitePool,
    update_id: i64,
    conversation_id: Option<&str>,
    chat_id: i64,
    user_id: i64,
    chat_type: &str,
    thread_id: Option<i64>,
    state: &str,
    reason: Option<&str>,
    text: &str,
    created_at: &str,
    dispatched_at: Option<&str>,
    completed_at: Option<&str>,
    run_id: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO telegram_updates (bot_id,update_id,chat_id,user_id,message_id,text, \
         conversation_id,state,run_id,created_at,updated_at,chat_type,message_thread_id, \
         response_reason,dispatched_at,completed_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,?11,?12,?13,?14,?15)",
    )
    .bind(BOT_ID)
    .bind(update_id)
    .bind(chat_id)
    .bind(user_id)
    .bind(update_id * 10)
    .bind(text)
    .bind(conversation_id)
    .bind(state)
    .bind(run_id)
    .bind(created_at)
    .bind(chat_type)
    .bind(thread_id)
    .bind(reason)
    .bind(dispatched_at)
    .bind(completed_at)
    .execute(pool)
    .await
    .expect("insert Telegram update");
}

#[allow(clippy::too_many_arguments)]
async fn insert_outbox(
    pool: &SqlitePool,
    update_id: i64,
    chat_id: i64,
    user_id: i64,
    kind: &str,
    chunk_index: i64,
    state: &str,
    attempts: i64,
    text: &str,
    created_at: &str,
    updated_at: &str,
    sent_at: Option<&str>,
    last_error: Option<&str>,
    thread_id: Option<i64>,
    proactive: bool,
) {
    sqlx::query(
        "INSERT INTO telegram_outbox (id,bot_id,chat_id,user_id,update_id,kind,chunk_index, \
         text,state,attempts,next_attempt_at,last_error,created_at,updated_at,message_thread_id, \
         is_proactive,sent_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
    )
    .bind(format!("fixture-outbox-{update_id}-{kind}-{chunk_index}"))
    .bind(BOT_ID)
    .bind(chat_id)
    .bind(user_id)
    .bind(update_id)
    .bind(kind)
    .bind(chunk_index)
    .bind(text)
    .bind(state)
    .bind(attempts)
    .bind(updated_at)
    .bind(last_error)
    .bind(created_at)
    .bind(updated_at)
    .bind(thread_id)
    .bind(proactive)
    .bind(sent_at)
    .execute(pool)
    .await
    .expect("insert Telegram outbox row");
}

#[derive(Default)]
struct Tokens {
    prompt: i64,
    completion: i64,
    cache_read: i64,
    cache_write: i64,
}

async fn insert_usage(
    pool: &SqlitePool,
    id: &str,
    conversation_id: &str,
    model: &str,
    auth_method: &str,
    tokens: Tokens,
    created_at: &str,
) {
    let Tokens {
        prompt,
        completion,
        cache_read,
        cache_write,
    } = tokens;
    sqlx::query(
        "INSERT INTO usage_metrics (id,conversation_id,provider,model,auth_method,prompt_tokens, \
         completion_tokens,total_tokens,created_at,cache_read_tokens,cache_write_tokens) \
         VALUES (?1,?2,'openai',?3,?4,?5,?6,?7,?8,?9,?10)",
    )
    .bind(id)
    .bind(conversation_id)
    .bind(model)
    .bind(auth_method)
    .bind(prompt)
    .bind(completion)
    .bind(prompt + completion)
    .bind(created_at)
    .bind(cache_read)
    .bind(cache_write)
    .execute(pool)
    .await
    .expect("insert LLM usage");
}

async fn insert_run(
    pool: &SqlitePool,
    id: &str,
    conversation_id: &str,
    state: &str,
    approval_state: &str,
    created_at: &str,
) {
    sqlx::query(
        "INSERT INTO runtime_runs (id,kind,state,source,conversation_id,title,provider,model, \
         policy_decision,approval_state,sandbox_state,effective_scope,created_at,updated_at) \
         VALUES (?1,'chat',?2,'telegram',?3,'Telegram backlog','openai','gpt-5.4','allow', \
         ?4,'unknown','workspace',?5,?5)",
    )
    .bind(id)
    .bind(state)
    .bind(conversation_id)
    .bind(approval_state)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("insert active Telegram run");
}

async fn seed(pool: &SqlitePool, now: DateTime<Utc>) -> Value {
    let now_stamp = stamp(now, 0);
    let private = "tg-private-fixture";
    let group = "tg-group-fixture";
    let topic = "tg-topic-fixture";
    let unknown = "tg-unknown-fixture";
    let legacy = "tg-legacy-fixture";
    let origin = stamp(now, 8 * 86_400);

    for (id, title) in [
        (private, "Private fixture"),
        (group, "Group fixture"),
        (topic, "Topic fixture"),
        (unknown, "Unknown-cost fixture"),
        (legacy, "Legacy timing fixture"),
    ] {
        insert_conversation(pool, id, title, &origin).await;
    }
    for (conversation, chat_id, user_id) in [
        (private, 10_001_i64, 10_001_i64),
        (unknown, 10_002_i64, 10_002_i64),
        (legacy, 10_003_i64, 10_003_i64),
    ] {
        sqlx::query(
            "INSERT INTO telegram_chat_bindings (bot_id,chat_id,user_id,conversation_id,created_at) \
             VALUES (?1,?2,?3,?4,?5)",
        )
        .bind(BOT_ID)
        .bind(chat_id)
        .bind(user_id)
        .bind(conversation)
        .bind(&origin)
        .execute(pool)
        .await
        .expect("bind private Telegram conversation");
    }
    for (conversation, chat_id, thread_id, title) in [
        (group, -20_001_i64, 0_i64, "Group fixture"),
        (topic, -20_002_i64, 42_i64, "Topic fixture · 42"),
    ] {
        sqlx::query(
            "INSERT INTO telegram_group_bindings (bot_id,chat_id,thread_id,conversation_id,title,created_at) \
             VALUES (?1,?2,?3,?4,?5,?6)",
        )
        .bind(BOT_ID)
        .bind(chat_id)
        .bind(thread_id)
        .bind(conversation)
        .bind(title)
        .bind(&origin)
        .execute(pool)
        .await
        .expect("bind group or topic conversation");
    }

    let p1 = stamp(now, 1_200);
    let p1_dispatch = stamp(now, 1_190);
    let p1_complete = stamp(now, 1_180);
    let p1_first_send = stamp(now, 1_175);
    let p1_final_send = stamp(now, 1_170);
    insert_update(
        pool,
        1,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "completed",
        Some("direct"),
        "direct reply fixture",
        &p1,
        Some(&p1_dispatch),
        Some(&p1_complete),
        None,
    )
    .await;
    insert_outbox(
        pool,
        1,
        10_001,
        10_001,
        "result",
        0,
        "sent",
        0,
        "first result chunk",
        &p1_complete,
        &p1_first_send,
        Some(&p1_first_send),
        None,
        None,
        false,
    )
    .await;
    insert_outbox(
        pool,
        1,
        10_001,
        10_001,
        "result",
        1,
        "sent",
        0,
        "final result chunk",
        &p1_complete,
        &p1_final_send,
        Some(&p1_final_send),
        None,
        None,
        false,
    )
    .await;
    insert_outbox(
        pool,
        1,
        10_001,
        10_001,
        "notice",
        0,
        "sent",
        0,
        "operator notice",
        &p1_complete,
        &p1_final_send,
        Some(&p1_final_send),
        None,
        None,
        false,
    )
    .await;

    let p2 = stamp(now, 900);
    insert_update(
        pool,
        2,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "completed",
        Some("silent"),
        "silent turn fixture",
        &p2,
        None,
        Some(&p2),
        None,
    )
    .await;
    let p3 = stamp(now, 800);
    insert_update(
        pool,
        3,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "failed",
        Some("direct"),
        "failed run fixture",
        &p3,
        None,
        Some(&p3),
        None,
    )
    .await;

    let group_created = stamp(now, 1_100);
    let group_dispatch = stamp(now, 1_090);
    let group_complete = stamp(now, 1_080);
    let group_sent = stamp(now, 1_070);
    insert_update(
        pool,
        4,
        Some(group),
        -20_001,
        20_001,
        "supergroup",
        None,
        "completed",
        Some("proactive"),
        "proactive group fixture",
        &group_created,
        Some(&group_dispatch),
        Some(&group_complete),
        None,
    )
    .await;
    insert_outbox(
        pool,
        4,
        -20_001,
        20_001,
        "result",
        0,
        "sent",
        0,
        "proactive result",
        &group_complete,
        &group_sent,
        Some(&group_sent),
        None,
        None,
        true,
    )
    .await;

    let cooldown = stamp(now, 700);
    insert_update(
        pool,
        5,
        Some(group),
        -20_001,
        20_001,
        "supergroup",
        None,
        "completed",
        Some("cooldown"),
        "accepted cooldown fixture",
        &cooldown,
        None,
        Some(&cooldown),
        None,
    )
    .await;
    let mentions = stamp(now, 600);
    insert_update(
        pool,
        6,
        Some(topic),
        -20_002,
        20_002,
        "supergroup",
        Some(42),
        "completed",
        Some("mentions_only"),
        "accepted mentions-only fixture",
        &mentions,
        None,
        Some(&mentions),
        None,
    )
    .await;

    let pending = stamp(now, 400);
    insert_update(
        pool,
        7,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "completed",
        Some("direct"),
        "pending reply fixture",
        &pending,
        None,
        Some(&pending),
        None,
    )
    .await;
    insert_outbox(
        pool,
        7,
        10_001,
        10_001,
        "result",
        0,
        "pending",
        0,
        "pending chunk one",
        &pending,
        &now_stamp,
        None,
        None,
        None,
        false,
    )
    .await;
    insert_outbox(
        pool,
        7,
        10_001,
        10_001,
        "result",
        1,
        "pending",
        0,
        "pending chunk two",
        &pending,
        &now_stamp,
        None,
        None,
        None,
        false,
    )
    .await;

    let retrying = stamp(now, 300);
    insert_update(
        pool,
        8,
        Some(topic),
        -20_002,
        20_002,
        "supergroup",
        Some(42),
        "completed",
        Some("direct"),
        "retrying reply fixture",
        &retrying,
        None,
        Some(&retrying),
        None,
    )
    .await;
    insert_outbox(
        pool,
        8,
        -20_002,
        20_002,
        "result",
        0,
        "sent",
        1,
        "already delivered chunk",
        &retrying,
        &stamp(now, 280),
        Some(&stamp(now, 280)),
        Some("temporary Telegram send error"),
        Some(42),
        false,
    )
    .await;
    insert_outbox(
        pool,
        8,
        -20_002,
        20_002,
        "result",
        1,
        "pending",
        1,
        "retrying final chunk",
        &retrying,
        &now_stamp,
        None,
        Some("temporary Telegram send error"),
        Some(42),
        false,
    )
    .await;

    let cancelled = stamp(now, 200);
    insert_update(
        pool,
        9,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "completed",
        Some("direct"),
        "cancelled reply fixture",
        &cancelled,
        None,
        Some(&cancelled),
        None,
    )
    .await;
    insert_outbox(
        pool,
        9,
        10_001,
        10_001,
        "result",
        0,
        "cancelled",
        0,
        "cancelled result",
        &cancelled,
        &now_stamp,
        None,
        Some("operator cancelled delivery"),
        None,
        false,
    )
    .await;

    let unknown_input = stamp(now, 100);
    insert_update(
        pool,
        10,
        Some(unknown),
        10_002,
        10_002,
        "private",
        None,
        "completed",
        Some("silent"),
        "unknown-only cost fixture",
        &unknown_input,
        None,
        Some(&unknown_input),
        None,
    )
    .await;

    let legacy_input = stamp(now, 50);
    let legacy_updated = stamp(now, 40);
    insert_update(
        pool,
        11,
        Some(legacy),
        10_003,
        10_003,
        "private",
        None,
        "completed",
        None,
        "legacy timing fixture",
        &legacy_input,
        None,
        None,
        None,
    )
    .await;
    insert_outbox(
        pool,
        11,
        10_003,
        10_003,
        "result",
        0,
        "sent",
        0,
        "legacy sent receipt",
        &legacy_input,
        &legacy_updated,
        None,
        None,
        None,
        false,
    )
    .await;

    let old_input = stamp(now, 8 * 86_400);
    let old_dispatch = stamp(now, 8 * 86_400 - 10);
    let old_complete = stamp(now, 8 * 86_400 - 20);
    let old_sent = stamp(now, 8 * 86_400 - 30);
    insert_update(
        pool,
        12,
        Some(private),
        10_001,
        10_001,
        "private",
        None,
        "completed",
        Some("direct"),
        "outside seven day window",
        &old_input,
        Some(&old_dispatch),
        Some(&old_complete),
        None,
    )
    .await;
    insert_outbox(
        pool,
        12,
        10_001,
        10_001,
        "result",
        0,
        "sent",
        0,
        "old direct result",
        &old_complete,
        &old_sent,
        Some(&old_sent),
        None,
        None,
        false,
    )
    .await;

    insert_update(
        pool,
        90,
        None,
        55_001,
        55_001,
        "private",
        None,
        "ignored",
        Some("filtered"),
        "filtered traffic must not count",
        &stamp(now, 25),
        None,
        None,
        None,
    )
    .await;

    insert_usage(
        pool,
        "usage-known",
        private,
        "gpt-5.4",
        "apikey",
        Tokens {
            prompt: 100,
            completion: 20,
            cache_read: 10,
            cache_write: 5,
        },
        &p1,
    )
    .await;
    insert_usage(
        pool,
        "usage-unpriced",
        private,
        "unknown-fixture-model",
        "apikey",
        Tokens {
            prompt: 50,
            completion: 10,
            ..Tokens::default()
        },
        &p2,
    )
    .await;
    insert_usage(
        pool,
        "usage-subscription",
        private,
        "gpt-5.4",
        "oauth",
        Tokens {
            prompt: 8,
            completion: 2,
            ..Tokens::default()
        },
        &p1,
    )
    .await;
    insert_usage(
        pool,
        "usage-unknown-only",
        unknown,
        "unknown-fixture-model",
        "apikey",
        Tokens {
            prompt: 30,
            completion: 7,
            ..Tokens::default()
        },
        &unknown_input,
    )
    .await;
    insert_usage(
        pool,
        "usage-subscription-only",
        unknown,
        "gpt-5.4",
        "oauth",
        Tokens {
            prompt: 12,
            completion: 3,
            ..Tokens::default()
        },
        &unknown_input,
    )
    .await;
    insert_usage(
        pool,
        "usage-old",
        private,
        "gpt-5.4",
        "apikey",
        Tokens {
            prompt: 40,
            completion: 10,
            ..Tokens::default()
        },
        &old_input,
    )
    .await;

    for (id, run_state, approval_state) in [
        ("backlog-running", "running", "not_required"),
        ("backlog-approval", "awaiting_approval", "pending"),
        ("backlog-input", "awaiting_input", "not_required"),
    ] {
        insert_run(
            pool,
            id,
            private,
            run_state,
            approval_state,
            &stamp(now, 90 * 86_400),
        )
        .await;
    }

    sqlx::query(
        "UPDATE telegram_runtime_status SET state='connected',bot_id=?1,bot_username='metrics_fixture_bot', \
         token_fingerprint='fixture-fingerprint',last_error=NULL,updated_at=?2 WHERE id=1",
    )
    .bind(BOT_ID)
    .bind(&now_stamp)
    .execute(pool)
    .await
    .expect("seed channel connection status");
    sqlx::query("DELETE FROM telegram_connection_events WHERE bot_id=?")
        .bind(BOT_ID)
        .execute(pool)
        .await
        .expect("clear startup state event before controlled history");
    for (state, error_category, seconds_ago) in [
        ("connected", None, 31 * 86_400),
        ("error", Some("network"), 8 * 86_400),
        ("connected", None, 6 * 86_400),
        ("error", Some("network"), 21_600),
        ("connected", None, 3_600),
    ] {
        sqlx::query(
            "INSERT INTO telegram_connection_events (bot_id,state,error_category,created_at) \
             VALUES (?1,?2,?3,?4)",
        )
        .bind(BOT_ID)
        .bind(state)
        .bind(error_category)
        .bind(stamp(now, seconds_ago))
        .execute(pool)
        .await
        .expect("insert connection state transition");
    }

    json!({
        "ids": {"private": private, "group": group, "topic": topic, "unknown": unknown, "legacy": legacy},
        "timestamps": {
            "knownReceipt": p1,
            "knownDispatch": p1_dispatch,
            "knownEnqueue": p1_complete,
            "knownFinalSend": p1_final_send,
            "groupReceipt": group_created,
            "groupDispatch": group_dispatch,
            "groupEnqueue": group_complete,
            "groupFinalSend": group_sent,
            "legacyReceipt": legacy_input,
            "legacyUpdated": legacy_updated,
            "cooldownReceipt": cooldown,
            "oldReceipt": old_input,
            "latestReceipt": legacy_input
        },
        "knownCostUsd": estimate_cost_micro_usd("openai", "gpt-5.4", 100, 20, 10, 5) as f64 / 1_000_000.0,
        "oldCostUsd": estimate_cost_micro_usd("openai", "gpt-5.4", 40, 10, 0, 0) as f64 / 1_000_000.0,
        "botId": BOT_ID
    })
}

fn conversation<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["conversations"]
        .as_array()
        .expect("conversations array")
        .iter()
        .find(|conversation| conversation["id"] == id)
        .unwrap_or_else(|| panic!("conversation {id} missing from metrics: {body}"))
}

fn close_to(actual: &Value, expected: f64, message: &str) {
    let actual = actual
        .as_f64()
        .unwrap_or_else(|| panic!("{message}: {actual}"));
    assert!(
        (actual - expected).abs() < 0.000_000_001,
        "{message}: {actual} != {expected}"
    );
}

fn sum_field(buckets: &[Value], field: &str) -> i64 {
    buckets
        .iter()
        .map(|bucket| bucket[field].as_i64().unwrap_or_default())
        .sum()
}

async fn get_metrics(api: &support::signed::Signed, query: &str) -> (reqwest::StatusCode, Value) {
    api.call(
        reqwest::Method::GET,
        &format!("/api/channels/telegram/metrics?{query}"),
        None,
    )
    .await
}

async fn seed_backlog_updates(pool: &SqlitePool, now: DateTime<Utc>, conversation_id: &str) {
    for (update_id, run_id) in [
        (20, "backlog-running"),
        (21, "backlog-approval"),
        (22, "backlog-input"),
    ] {
        insert_update(
            pool,
            update_id,
            Some(conversation_id),
            10_001,
            10_001,
            "private",
            None,
            "running",
            Some("direct"),
            "current backlog fixture",
            &stamp(now, 90 * 86_400),
            None,
            None,
            Some(run_id),
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telegram_channel_metrics_obey_scope_time_lifecycle_and_cost_contract() {
    let home = tempfile::tempdir().expect("isolated RushDino home");
    let port = free_port().await;
    write_server_config(home.path(), port);
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    let pool = support::server::open_db(home.path()).await;
    let now = Utc::now();
    let fixtures = seed(&pool, now).await;
    seed_backlog_updates(&pool, now, fixtures["ids"]["private"].as_str().unwrap()).await;

    let unsigned = reqwest::Client::new()
        .get(format!(
            "{}/api/channels/telegram/metrics?range=24h&tzOffsetMinutes=0",
            server.api.base
        ))
        .send()
        .await
        .expect("send unsigned request");
    assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);

    for query in [
        "range=1d&tzOffsetMinutes=0",
        "range=24h&tzOffsetMinutes=1440",
        "range=24h&tzOffsetMinutes=-1440",
        "range=24h&tzOffsetMinutes=nope",
    ] {
        let (status, _) = get_metrics(&server.api, query).await;
        assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{query}");
    }
    for query in [
        "range=24h&tzOffsetMinutes=0&conversationId=missing-conversation",
        "range=24h&tzOffsetMinutes=0&conversationId=desktop",
    ] {
        let (status, _) = get_metrics(&server.api, query).await;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND, "{query}");
    }

    let (status, day) = get_metrics(&server.api, "range=24h&tzOffsetMinutes=1439").await;
    assert_eq!(status, reqwest::StatusCode::OK, "{day}");
    assert_eq!(day["range"], "24h");
    assert_eq!(day["bucketUnit"], "hour");
    assert_eq!(day["timeline"].as_array().map(Vec::len), Some(24));
    assert!(day["since"].as_str().is_some());
    assert!(day["generatedAt"].as_str().is_some());
    assert_eq!(day["connection"]["state"], "disabled");
    assert_eq!(day["connection"]["botUsername"], Value::Null);
    assert_eq!(day["connection"]["disconnects"], 1);
    assert_eq!(day["connection"]["lastError"], Value::Null);
    assert_eq!(
        day["connection"]["firstConnectedAt"],
        stamp(now, 31 * 86_400)
    );
    assert_eq!(day["connection"]["lastConnectedAt"], stamp(now, 3_600));
    assert!(
        day["connection"]["history"]
            .as_array()
            .expect("saved connection history")
            .iter()
            .any(|event| event["createdAt"] == stamp(now, 31 * 86_400)),
        "connection history is retained outside the selected activity window"
    );
    assert_eq!(
        day["connection"]["lastReceivedAt"],
        fixtures["timestamps"]["latestReceipt"]
    );
    assert_eq!(
        day["connection"]["lastSentAt"],
        fixtures["timestamps"]["legacyUpdated"]
    );

    let totals = &day["totals"];
    assert_eq!(
        totals["receivedMessages"], 11,
        "accepted silent policy skips remain received: {totals}"
    );
    assert_eq!(
        totals["replies"], 3,
        "two chunks and notices still form one result reply: {totals}"
    );
    assert_eq!(totals["activeConversations"], 5, "{totals}");
    assert_eq!(totals["activeParticipants"], 5, "{totals}");
    assert_eq!(totals["directReplies"], 2, "{totals}");
    assert_eq!(totals["proactiveReplies"], 1, "{totals}");
    assert_eq!(totals["silentTurns"], 2, "{totals}");
    assert_eq!(totals["cooldownSkips"], 1, "{totals}");
    assert_eq!(totals["mentionsOnlySkips"], 1, "{totals}");
    assert_eq!(
        totals["failedRuns"], 1,
        "failure remains separate from deliberate silence: {totals}"
    );
    assert_eq!(
        totals["pendingReplies"], 2,
        "count logical pending replies, not chunks: {totals}"
    );
    assert_eq!(totals["retryingReplies"], 1, "{totals}");
    assert_eq!(totals["cancelledReplies"], 1, "{totals}");
    assert_eq!(
        totals["runningRuns"], 1,
        "old active work remains in current backlog: {totals}"
    );
    assert_eq!(totals["awaitingApproval"], 1, "{totals}");
    assert_eq!(totals["awaitingInput"], 1, "{totals}");
    assert_eq!(
        totals["llmCalls"], 5,
        "usage includes silent and OAuth calls: {totals}"
    );
    assert_eq!(totals["promptTokens"], 200, "{totals}");
    assert_eq!(totals["completionTokens"], 42, "{totals}");
    assert_eq!(totals["cacheReadTokens"], 10, "{totals}");
    assert_eq!(totals["unpricedCalls"], 2, "{totals}");
    assert_eq!(totals["subscriptionCalls"], 2, "{totals}");
    close_to(
        &totals["estimatedCostUsd"],
        fixtures["knownCostUsd"].as_f64().unwrap(),
        "priced cost stays visible alongside unknown usage",
    );
    close_to(
        &totals["avgResponseMs"],
        30_000.0,
        "response time ends after the last sent result chunk",
    );
    close_to(
        &totals["p95ResponseMs"],
        30_000.0,
        "p95 uses complete logical response samples",
    );
    close_to(
        &totals["avgQueueMs"],
        10_000.0,
        "queue delay uses successful response samples",
    );
    close_to(
        &totals["avgProcessingMs"],
        10_000.0,
        "processing delay ends at result enqueue",
    );
    close_to(
        &totals["avgDeliveryMs"],
        10_000.0,
        "delivery delay starts at result enqueue",
    );

    let buckets = day["timeline"].as_array().unwrap();
    assert_eq!(sum_field(buckets, "receivedMessages"), 11, "{day}");
    assert_eq!(sum_field(buckets, "replies"), 3, "{day}");
    assert_eq!(sum_field(buckets, "totalTokens"), 242, "{day}");
    assert_eq!(sum_field(buckets, "unpricedCalls"), 2, "{day}");
    assert_eq!(sum_field(buckets, "subscriptionCalls"), 2, "{day}");

    let private = conversation(&day, fixtures["ids"]["private"].as_str().unwrap());
    assert_eq!(private["kind"], "private");
    assert_eq!(private["totals"]["receivedMessages"], 5, "{private}");
    assert_eq!(private["totals"]["replies"], 1, "{private}");
    assert_eq!(private["totals"]["pendingReplies"], 1, "{private}");
    assert_eq!(private["totals"]["cancelledReplies"], 1, "{private}");
    assert_eq!(private["totals"]["llmCalls"], 3, "{private}");
    assert_eq!(private["totals"]["unpricedCalls"], 1, "{private}");
    assert_eq!(private["totals"]["subscriptionCalls"], 1, "{private}");
    close_to(
        &private["totals"]["estimatedCostUsd"],
        fixtures["knownCostUsd"].as_f64().unwrap(),
        "conversation cost is scoped",
    );

    let group = conversation(&day, fixtures["ids"]["group"].as_str().unwrap());
    assert_eq!(group["kind"], "group");
    assert_eq!(
        group["totals"]["receivedMessages"], 2,
        "accepted cooldown text is in conversation history: {group}"
    );
    assert_eq!(group["totals"]["cooldownSkips"], 1, "{group}");
    assert_eq!(group["totals"]["proactiveReplies"], 1, "{group}");
    assert_eq!(
        group["lastReceivedAt"],
        fixtures["timestamps"]["cooldownReceipt"]
    );
    close_to(
        &group["totals"]["estimatedCostUsd"],
        0.0,
        "no LLM calls is known zero cost",
    );

    let topic = conversation(&day, fixtures["ids"]["topic"].as_str().unwrap());
    assert_eq!(topic["kind"], "topic");
    assert_eq!(topic["totals"]["receivedMessages"], 2, "{topic}");
    assert_eq!(topic["totals"]["mentionsOnlySkips"], 1, "{topic}");
    assert_eq!(
        topic["totals"]["retryingReplies"], 1,
        "chunk retries count once: {topic}"
    );
    assert_eq!(topic["lastError"], "temporary Telegram send error");

    let unknown = conversation(&day, fixtures["ids"]["unknown"].as_str().unwrap());
    assert_eq!(unknown["totals"]["llmCalls"], 2, "{unknown}");
    assert_eq!(unknown["totals"]["unpricedCalls"], 1, "{unknown}");
    assert_eq!(unknown["totals"]["subscriptionCalls"], 1, "{unknown}");
    assert_eq!(
        unknown["totals"]["estimatedCostUsd"],
        Value::Null,
        "unknown and OAuth-only usage is not zero cost: {unknown}"
    );

    let legacy = conversation(&day, fixtures["ids"]["legacy"].as_str().unwrap());
    assert_eq!(legacy["kind"], "private");
    assert_eq!(
        legacy["totals"]["replies"], 1,
        "legacy successful receipts remain logical replies: {legacy}"
    );
    assert_eq!(
        legacy["lastSentAt"],
        fixtures["timestamps"]["legacyUpdated"]
    );
    for field in [
        "avgResponseMs",
        "p95ResponseMs",
        "avgQueueMs",
        "avgProcessingMs",
        "avgDeliveryMs",
    ] {
        assert_eq!(
            legacy["totals"][field],
            Value::Null,
            "legacy timestamps stay unknown: {legacy}"
        );
    }

    let gpt = day["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["model"] == "gpt-5.4")
        .expect("priced model aggregate");
    assert_eq!(
        gpt["calls"], 3,
        "OAuth usage aggregates by model but is not priced: {gpt}"
    );
    assert_eq!(gpt["promptTokens"], 120, "{gpt}");
    assert_eq!(gpt["completionTokens"], 25, "{gpt}");
    assert_eq!(gpt["cacheReadTokens"], 10, "{gpt}");
    assert_eq!(gpt["subscriptionCalls"], 2, "{gpt}");
    assert_eq!(gpt["unpricedCalls"], 0, "{gpt}");
    close_to(
        &gpt["estimatedCostUsd"],
        fixtures["knownCostUsd"].as_f64().unwrap(),
        "priced model excludes subscription usage",
    );
    let unknown_model = day["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["model"] == "unknown-fixture-model")
        .expect("unknown model aggregate");
    assert_eq!(unknown_model["calls"], 2, "{unknown_model}");
    assert_eq!(unknown_model["unpricedCalls"], 2, "{unknown_model}");
    assert_eq!(
        unknown_model["estimatedCostUsd"],
        Value::Null,
        "{unknown_model}"
    );

    for (query, range, unit, buckets_len) in [
        ("range=7d&tzOffsetMinutes=-1439", "7d", "day", 7_usize),
        ("range=30d&tzOffsetMinutes=0", "30d", "day", 30_usize),
    ] {
        let (status, body) = get_metrics(&server.api, query).await;
        assert_eq!(status, reqwest::StatusCode::OK, "{body}");
        assert_eq!(body["range"], range);
        assert_eq!(body["bucketUnit"], unit);
        assert_eq!(body["timeline"].as_array().map(Vec::len), Some(buckets_len));
        let expected_old = i64::from(range == "30d");
        assert_eq!(
            body["totals"]["receivedMessages"],
            11 + expected_old,
            "older accepted text follows selected range: {body}"
        );
        assert_eq!(body["totals"]["replies"], 3 + expected_old, "{body}");
        assert_eq!(
            body["totals"]["disconnects"],
            Value::Null,
            "disconnects belong to connection, not totals: {body}"
        );
        assert_eq!(
            body["connection"]["disconnects"],
            if range == "30d" { 2 } else { 1 },
            "{body}"
        );
        let expected_cost = fixtures["knownCostUsd"].as_f64().unwrap()
            + if range == "30d" {
                fixtures["oldCostUsd"].as_f64().unwrap()
            } else {
                0.0
            };
        close_to(
            &body["totals"]["estimatedCostUsd"],
            expected_cost,
            "selected range changes recorded cost",
        );
        assert_eq!(
            body["totals"]["runningRuns"], 1,
            "current backlog ignores history range: {body}"
        );
        assert_eq!(body["totals"]["awaitingApproval"], 1, "{body}");
        assert_eq!(body["totals"]["awaitingInput"], 1, "{body}");
    }

    let (status, filtered) = get_metrics(
        &server.api,
        &format!(
            "range=24h&tzOffsetMinutes=0&conversationId={}",
            fixtures["ids"]["legacy"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{filtered}");
    assert_eq!(filtered["conversations"].as_array().map(Vec::len), Some(1));
    assert_eq!(filtered["totals"]["receivedMessages"], 1, "{filtered}");
    assert_eq!(filtered["totals"]["replies"], 1, "{filtered}");
    assert_eq!(filtered["totals"]["llmCalls"], 0, "{filtered}");
    assert_eq!(
        filtered["connection"]["lastReceivedAt"],
        fixtures["timestamps"]["legacyReceipt"]
    );
    assert_eq!(
        filtered["connection"]["lastSentAt"],
        fixtures["timestamps"]["legacyUpdated"]
    );
    assert_eq!(
        filtered["connection"]["disconnects"], 1,
        "connection history remains channel-wide under a conversation filter"
    );

    // An unconfirmed operator question remains visible even outside the selected range.
    let old_notice = stamp(now, 8 * 86_400);
    sqlx::query("UPDATE telegram_outbox SET state='uncertain',sent_at=NULL,last_error='Telegram delivery could not be confirmed.',created_at=?,updated_at=? WHERE id='fixture-outbox-1-notice-0'")
        .bind(&old_notice).bind(&old_notice).execute(&pool).await.unwrap();
    let (status, unconfirmed_notice) =
        get_metrics(&server.api, "range=24h&tzOffsetMinutes=0").await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(unconfirmed_notice["totals"]["unconfirmedReplies"], 1);
    assert_eq!(
        unconfirmed_notice["totals"]["replies"], day["totals"]["replies"],
        "notices must remain separate from result reply counts"
    );
    assert_eq!(
        unconfirmed_notice["totals"]["pendingReplies"],
        day["totals"]["pendingReplies"]
    );
    let origin = conversation(
        &unconfirmed_notice,
        fixtures["ids"]["private"].as_str().unwrap(),
    );
    assert_eq!(origin["totals"]["unconfirmedReplies"], 1);

    let evidence = json!({
        "api": "/api/channels/telegram/metrics",
        "contract": "Telegram channel metrics: HMAC, scope, ranges, lifecycle, costs, logical replies, and recorded latency",
        "fixtures": fixtures,
        "observed24h": day,
        "observedLegacyFilter": filtered,
        "observedUnconfirmedNotice": unconfirmed_notice,
        "checks": {
            "unsignedRejected": true,
            "invalidRangeAndOffsetRejected": true,
            "desktopAndUnknownFilterRejected": true,
            "chunksDeduplicatedAndNoticesExcluded": true,
            "silentCooldownMentionsOnlyAndFailureSeparated": true,
            "pendingRetryCancelledLifecycleCountedOnce": true,
            "unpricedAndSubscriptionCostDistinguished": true,
            "legacyLatencyRemainsNull": true,
            "backlogIndependentOfRange": true,
            "connectionTransitionsCounted": true
        }
    });
    support::server::write_artifact("channel_metrics.json", &evidence);

    pool.close().await;
    server.kill().await;
}
