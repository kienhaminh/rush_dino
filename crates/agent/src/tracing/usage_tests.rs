use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

use super::super::{retention, usage};

async fn test_pool() -> SqlitePool {
    rushdino_common::test_db::memory_pool()
        .await
        .expect("test database")
}

fn instant(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid RFC 3339 timestamp")
        .with_timezone(&Utc)
}

async fn add_call(
    pool: &SqlitePool,
    id: &str,
    started_at: &str,
    attributes_json: Option<&str>,
    retention_pin: bool,
) {
    sqlx::query(
        "INSERT INTO trace_spans (span_id, trace_id, kind, name, status, retention_pin, \
         provider, model, attributes_json, duration_ms, started_at, created_at) \
         VALUES (?1, ?1, 'llm_call', 'llm_call', 'ok', ?2, 'openai', 'gpt-test', ?3, 10, ?4, ?4)",
    )
    .bind(id)
    .bind(if retention_pin { 1_i64 } else { 0_i64 })
    .bind(attributes_json)
    .bind(started_at)
    .execute(pool)
    .await
    .expect("insert LLM call span");
}

async fn usage_since(pool: &SqlitePool, since: &str) -> Vec<usage::UsageBucket> {
    usage::buckets(pool, since, "%Y-%m-%d", "0 minutes")
        .await
        .expect("read usage buckets")
}

#[tokio::test]
async fn buckets_merge_ttft_sums_and_counts_from_rolled_and_detailed_calls() {
    let pool = test_pool().await;
    for (id, ttft) in [("r1", 100), ("r2", 300), ("r3", 600), ("r4", 1_000)] {
        let day = if id == "r4" {
            "2026-10-04"
        } else {
            "2026-10-03"
        };
        let attributes = format!(r#"{{"ttftMs":{ttft}}}"#);
        add_call(
            &pool,
            id,
            &format!("{day}T12:00:00Z"),
            Some(&attributes),
            false,
        )
        .await;
    }

    retention::run(&pool, 1, instant("2026-11-10T00:00:00Z"))
        .await
        .expect("roll up old spans");
    add_call(
        &pool,
        "d1",
        "2026-11-09T12:00:00Z",
        Some(r#"{"ttftMs":5000}"#),
        false,
    )
    .await;

    let buckets = usage::buckets(&pool, "2026-10-01", "%Y", "0 minutes")
        .await
        .expect("read yearly usage bucket");
    assert_eq!(buckets.len(), 1);
    let bucket = &buckets[0];
    assert_eq!(bucket.bucket, "2026");
    assert_eq!((bucket.ttft_sum, bucket.ttft_count), (7_000, 5));
    assert_eq!(bucket.ttft_sum / bucket.ttft_count, 1_400);
}

#[tokio::test]
async fn only_nonnegative_integer_ttft_values_count_in_rollups_and_details() {
    let pool = test_pool().await;
    let cases = [
        None,
        Some("{}"),
        Some(r#"{"ttftMs":-1}"#),
        Some(r#"{"ttftMs":1.5}"#),
        Some(r#"{"ttftMs":9223372036854775808}"#),
        Some(r#"{"ttftMs":"4"}"#),
        Some(r#"{"ttftMs":null}"#),
        Some("not-json"),
        Some(r#"{"ttftMs":0}"#),
    ];
    for (index, attributes) in cases.iter().enumerate() {
        add_call(
            &pool,
            &format!("rolled-{index}"),
            "2026-11-06T12:00:00Z",
            *attributes,
            false,
        )
        .await;
        add_call(
            &pool,
            &format!("detail-{index}"),
            "2026-11-10T12:00:00Z",
            *attributes,
            false,
        )
        .await;
    }
    retention::run(&pool, 1, instant("2026-11-10T00:00:00Z"))
        .await
        .expect("roll up old spans");

    let buckets = usage_since(&pool, "2026-11-06").await;
    let by_day: std::collections::BTreeMap<_, _> = buckets
        .into_iter()
        .map(|bucket| (bucket.bucket.clone(), bucket))
        .collect();
    for day in ["2026-11-06", "2026-11-10"] {
        let bucket = &by_day[day];
        assert_eq!(bucket.calls, 9);
        assert_eq!((bucket.ttft_sum, bucket.ttft_count), (0, 1), "{day}");
    }
}

#[tokio::test]
async fn retained_boundary_spans_do_not_double_count_with_their_rollup() {
    let pool = test_pool().await;
    add_call(
        &pool,
        "before-boundary",
        "2026-11-08T10:00:00Z",
        Some(r#"{"ttftMs":100}"#),
        true,
    )
    .await;
    add_call(
        &pool,
        "after-boundary",
        "2026-11-08T13:00:00Z",
        Some(r#"{"ttftMs":250}"#),
        true,
    )
    .await;

    retention::run(&pool, 1, instant("2026-11-10T00:00:00Z"))
        .await
        .expect("roll up old spans while preserving pinned spans");
    let retained: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE substr(started_at, 1, 10) = '2026-11-08'",
    )
    .fetch_one(&pool)
    .await
    .expect("count retained spans");
    assert_eq!(retained, 2);

    let buckets = usage_since(&pool, "2026-11-08T12:00:00Z").await;
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0].calls, 1);
    assert_eq!((buckets[0].ttft_sum, buckets[0].ttft_count), (250, 1));
}

#[tokio::test]
async fn retention_removes_old_orphans_but_preserves_pinned_and_recent_associations() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES('a','telegram','tg-a')").execute(&pool).await.unwrap();
    for (id, created_at) in [
        ("purged", "2026-11-06"),
        ("pinned", "2026-11-06"),
        ("queued", "2026-11-10"),
        ("dropped", "2026-11-06"),
    ] {
        sqlx::query("INSERT INTO trace_bot_services(trace_id,account_id,service_key,service_identity_id,created_at) VALUES(?,'a','telegram','tg-a',?)").bind(id).bind(created_at).execute(&pool).await.unwrap();
    }
    add_call(&pool, "purged", "2026-11-06T12:00:00Z", None, false).await;
    add_call(&pool, "pinned", "2026-11-06T12:00:00Z", None, true).await;
    retention::run(&pool, 1, instant("2026-11-10T00:00:00Z"))
        .await
        .unwrap();
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT trace_id FROM trace_bot_services ORDER BY trace_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, ["pinned", "queued"]);

    let empty_pool = test_pool().await;
    sqlx::query("INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES('a','telegram','tg-a')").execute(&empty_pool).await.unwrap();
    sqlx::query("INSERT INTO trace_bot_services(trace_id,account_id,service_key,service_identity_id,created_at) VALUES('dropped','a','telegram','tg-a','2026-11-06')").execute(&empty_pool).await.unwrap();
    retention::run(&empty_pool, 1, instant("2026-11-10T00:00:00Z"))
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_bot_services")
        .fetch_one(&empty_pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "orphan cleanup does not depend on a rollup");
}

#[tokio::test]
async fn usage_recovers_legacy_owners_without_rewriting_or_double_counting() {
    let pool = test_pool().await;
    let day = "2026-11-08T10:00:00Z";
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO agent_messages(id,from_agent,to_agent,queue_key,content,created_at)
            VALUES ('msg',(SELECT id FROM bots WHERE is_main=1),'egg','egg@channel-Team','Review','2026-11-08T10:00:00Z');
         INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,trace_id,created_at,updated_at)
            VALUES ('run','assistant','completed','desktop','Task','p','m','old','now','now'),
                   ('x','assistant','completed','desktop','Task','p','m','conflict','now','now'),
                   ('y','assistant','completed','desktop','Task','p','m','conflict','now','now');",
    ).execute(&pool).await.unwrap();
    for (id, name, agent, chat, attrs) in [
        ("old", "request", None, "desktop", None),
        ("parent", "request", Some(main_id.as_str()), "desktop", None),
        ("conflict", "request", None, "desktop", None),
        (
            "receipt",
            "inbox: egg",
            None,
            "inbox-egg@channel-Team",
            Some(r#"{"messageId":"msg"}"#),
        ),
        (
            "wrong",
            "inbox: egg",
            None,
            "inbox-egg@channel-Other",
            Some(r#"{"messageId":"msg"}"#),
        ),
        ("orphan", "request", None, "desktop", None),
    ] {
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,agent_id,conversation_id,attributes_json,status,started_at,created_at)
                     VALUES (?1,?1,'request',?2,?3,?4,?5,'ok',?6,?6)")
            .bind(id).bind(name).bind(agent).bind(chat).bind(attrs).bind(day)
            .execute(&pool).await.unwrap();
    }
    for (id, trace, parent, agent, purpose) in [
        ("a", "old", "old", None, "chat"),
        ("b", "old", "old", Some(""), "tool_loop"),
        ("c", "parent", "parent", None, "chat"),
        ("d", "receipt", "receipt", None, "inbox"),
        ("e", "old", "old", Some("egg"), "chat"),
        ("f", "conflict", "conflict", None, "chat"),
        ("g", "wrong", "wrong", None, "inbox"),
        ("h", "orphan", "orphan", None, "chat"),
        ("i", "old", "old", None, "dreaming"),
        ("j", "orphan", "parent", None, "chat"),
    ] {
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,parent_span_id,kind,name,agent_id,status,
                    attributes_json,prompt_tokens,completion_tokens,cost_micro_usd,started_at,created_at)
                    VALUES (?1,?2,?3,'llm_call','llm_call',?4,'ok',json_object('purpose',?5),8,2,50,?6,?6)")
            .bind(id).bind(trace).bind(parent).bind(agent).bind(purpose).bind(day)
            .execute(&pool).await.unwrap();
    }
    let since = "2026-11-07T00:00:00Z";
    let check = |rows: Vec<usage::BotUsage>| {
        assert_eq!(rows.len(), 3);
        for (id, tokens, turns) in [(main_id.as_str(), 30, 2), ("egg", 20, 2), ("", 50, 4)] {
            let row = rows.iter().find(|r| r.agent_id == id).unwrap();
            assert_eq!(row.total_tokens, tokens);
            assert_eq!(row.turns, Some(turns));
            assert_eq!(row.cost_micro_usd, Some(tokens * 5));
        }
    };
    check(usage::bots(&pool, since).await.unwrap());
    let now = instant("2026-11-10T00:00:00Z");
    retention::run(&pool, 30, now).await.unwrap();
    check(usage::bots(&pool, since).await.unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM trace_spans WHERE kind='llm_call' AND COALESCE(agent_id,'')=''"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        9
    );

    // Once detail expires, the stored daily totals still count exactly once.
    retention::run(&pool, 0, now).await.unwrap();
    let rows = usage::bots(&pool, since).await.unwrap();
    assert_eq!(rows.iter().map(|r| r.total_tokens).sum::<i64>(), 100);
    let unknown = rows.iter().find(|r| r.agent_id.is_empty()).unwrap();
    assert_eq!(unknown.total_tokens, 90);
    assert_eq!(unknown.turns, None);
    assert_eq!(unknown.cost_micro_usd, None);
}
