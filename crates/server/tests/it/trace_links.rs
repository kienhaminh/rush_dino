//! Linked background traces stay separate from the originating turn and require operator auth.
use crate::support::{
    self,
    signed::{OwnedServer, Signed},
};
use reqwest::{Method, StatusCode};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::Value;

#[tokio::test]
async fn trace_detail_exposes_separate_linked_background_costs() {
    let home = tempfile::tempdir().unwrap();
    let secret = "trace-link-test-secret";
    let credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    let (app, state) =
        support::build_test_app_with_state(home.path(), AppConfig::default(), credentials).await;
    let pool = state.pool();
    let now = chrono::Utc::now().to_rfc3339();
    for (id, trace, parent, status, attrs, cost, duration) in [
        ("chat-root", "chat", None, "ok", "{}", 2, 10),
        (
            "bg-root",
            "background",
            None,
            "error",
            r#"{"origin_trace_id":"chat"}"#,
            0,
            20,
        ),
        ("bg-llm", "background", Some("bg-root"), "ok", "{}", 35, 15),
        ("other-root", "other", None, "ok", "{}", 9, 5),
        (
            "other-child",
            "other",
            Some("other-root"),
            "ok",
            r#"{"origin_trace_id":"chat"}"#,
            10,
            5,
        ),
    ] {
        sqlx::query("INSERT INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status, attributes_json, cost_micro_usd, duration_ms, started_at, ended_at, created_at) VALUES (?, ?, ?, 'request', 'test', ?, ?, ?, ?, ?8, ?8, ?8)")
            .bind(id).bind(trace).bind(parent).bind(status).bind(attrs).bind(cost).bind(duration).bind(&now).execute(pool.as_ref()).await.unwrap();
    }
    sqlx::query("UPDATE trace_spans SET conversation_id = 'conversation', project_id = 'project' WHERE span_id = 'bg-root'")
        .execute(pool.as_ref()).await.unwrap();
    // Retained trace details must survive maintenance before the first read.
    rushdino_agent::tracing::retention::run(
        pool.as_ref(),
        AppConfig::default().tracing.retention_days,
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    let server = OwnedServer::start(app).await;
    let path = "/api/traces/chat";
    let unsigned = reqwest::get(format!("{}{path}", server.base))
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
    let client = Signed::new(server.base.clone(), secret);
    let (status, detail): (_, Value) = client.call(Method::GET, path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["spans"].as_array().unwrap().len(), 1);
    assert_eq!(detail["root"]["span"]["durationMs"], 10);
    assert_eq!(detail["root"]["span"]["costMicroUsd"], 2);
    let links = detail["linkedTraces"].as_array().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["traceId"], "background");
    assert_eq!(links[0]["status"], "error");
    assert_eq!(links[0]["conversationId"], "conversation");
    assert_eq!(links[0]["projectId"], "project");
    assert_eq!(links[0]["costMicroUsd"], 35);
    let (status, background) = client
        .call(Method::GET, "/api/traces/background", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(background["spans"].as_array().unwrap().len(), 2);
    support::server::write_artifact("trace_links.json", &detail);
}
