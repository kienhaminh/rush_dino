use std::sync::Arc;

use chrono::Utc;
use sqlx::SqlitePool;

use rushdino_common::db::run_migrations;

use super::*;

#[tokio::test]
async fn latest_usage_for_conversation_returns_the_latest_sample() {
    let pool = SqlitePool::connect(":memory:")
        .await
        .expect("connect sqlite");
    run_migrations(&pool).await.expect("run migrations");

    let store = UsageMetricsStore::new(Arc::new(pool));

    let conversation_id = "test-conv-oauth-filter";
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES (?1, ?2, 'desktop', ?3, ?4)",
    )
    .bind(conversation_id)
    .bind("test")
    .bind(now.clone())
    .bind(now)
    .execute(store.pool.as_ref())
    .await
    .expect("insert conversation");

    let oauth_usage = rushdino_providers::types::Usage {
        prompt_tokens: 10,
        completion_tokens: 5,
        total_tokens: 15,
        ..Default::default()
    };
    store
        .insert_usage(
            conversation_id,
            "openai",
            "gpt-4o",
            "oauth",
            &oauth_usage,
            None,
            None,
        )
        .await
        .expect("insert oauth usage");

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    let apikey_usage = rushdino_providers::types::Usage {
        prompt_tokens: 20,
        completion_tokens: 10,
        total_tokens: 30,
        ..Default::default()
    };
    store
        .insert_usage(
            conversation_id,
            "openai",
            "gpt-4o",
            "apikey",
            &apikey_usage,
            None,
            None,
        )
        .await
        .expect("insert apikey usage");

    let latest = store
        .latest_usage_for_conversation(conversation_id)
        .await
        .expect("latest usage");
    let Some(latest) = latest else {
        panic!("expected latest usage row");
    };
    assert_eq!(latest.provider, "openai");
    assert_eq!(latest.model, "gpt-4o");
    assert_eq!(latest.total_tokens, 30);
}

#[tokio::test]
async fn insert_usage_records_timing() {
    use sqlx::Row;

    let pool = SqlitePool::connect(":memory:")
        .await
        .expect("connect sqlite");
    run_migrations(&pool).await.expect("run migrations");

    let store = UsageMetricsStore::new(Arc::new(pool.clone()));

    // Insert a conversation first (FK requirement)
    let conversation_id = "test-conv-timing";
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES (?1, ?2, 'desktop', ?3, ?4)",
    )
    .bind(conversation_id)
    .bind("timing test")
    .bind(&now)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("insert conversation");

    let usage = rushdino_providers::types::Usage {
        prompt_tokens: 50,
        completion_tokens: 20,
        total_tokens: 70,
        ..Default::default()
    };
    store
        .insert_usage(
            conversation_id,
            "anthropic",
            "claude-sonnet-4-6",
            "apikey",
            &usage,
            Some(312),  // ttft_ms
            Some(1850), // total_ms
        )
        .await
        .expect("insert usage with timing");

    let row =
        sqlx::query("SELECT ttft_ms, total_ms FROM usage_metrics WHERE conversation_id = ?1")
            .bind(conversation_id)
            .fetch_one(&pool)
            .await
            .expect("fetch usage row");

    assert_eq!(row.get::<Option<i64>, _>("ttft_ms"), Some(312));
    assert_eq!(row.get::<Option<i64>, _>("total_ms"), Some(1850));
}
