use std::sync::Arc;

use super::*;

#[tokio::test]
async fn captured_bot_lifetime_follows_its_spans_but_not_other_actors() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO bots (id,slug) VALUES ('11111111-1111-4111-8111-111111111111','scout'), ('22222222-2222-4222-8222-222222222222','other')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let account: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug='scout'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let root = TraceContext::new(
        TraceStore::new(pool.clone(), vec![], 2000, 32),
        "trace",
        None,
        "openai",
        "test",
        "oauth",
        None,
    );
    root.bind_bot_account(&account, &account);
    let child = root.child(SpanStart::new(SpanKind::AgentRun, "child"));
    let other = root.child(SpanStart {
        attribution: Attribution {
            agent_id: Some("22222222-2222-4222-8222-222222222222".into()),
            ..Default::default()
        },
        ..SpanStart::new(SpanKind::AgentRun, "other")
    });
    other.record_bot_service("provider:anthropic").await;
    child.record_bot_service("provider:openai").await;
    child.record_bot_service("provider:openai").await;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT account_id, service_key FROM trace_bot_services WHERE trace_id='trace'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(rows, vec![(account, "provider:openai".into())]);
}

#[tokio::test]
async fn failed_provider_call_records_actual_provider_not_trace_label() {
    use rushdino_providers::{types::ProviderConfig, ProviderService};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query(
        "INSERT INTO bots (id,slug) VALUES ('11111111-1111-4111-8111-111111111111','scout')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let account: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug='scout'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let trace = TraceContext::new(
        TraceStore::new(pool.clone(), vec![], 2000, 32),
        "failed-call",
        None,
        "anthropic",
        "test",
        "oauth",
        None,
    );
    trace.bind_bot_account(&account, &account);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = [0u8; 4096];
        assert!(socket.read(&mut buffer).await.unwrap() > 0);
        socket
            .write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
    });
    let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "test".into(),
        api_key: "fixture-key".into(),
        base_url: Some(format!("http://{address}/v1")),
    })
    .unwrap();
    let request = serde_json::from_value(serde_json::json!({"messages": []})).unwrap();
    let result = crate::tracing::scope::within(
        Some(&trace),
        crate::tracing::traced::chat(&provider, request, crate::tracing::Purpose::Chat, None),
    )
    .await;
    assert!(result.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT account_id, service_key FROM trace_bot_services WHERE trace_id='failed-call'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(rows, vec![(account, "provider:openrouter".into())]);
}
