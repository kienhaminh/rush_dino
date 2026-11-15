use crate::support;

use std::{path::Path, sync::Arc, time::Duration};

use axum::{
    routing::{get, post},
    Json, Router,
};
use rushdino_agent::{
    images::{ImageGenerator, ImageRequest},
    tool_registry::Tool,
    tools::web_search::WebSearchTool,
};
use rushdino_common::{
    jev::JevClient, service_usage::ServiceUsageStore, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

#[tokio::test]
async fn paid_tool_requests_reach_metrics_without_counting_validation_or_rejections() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = support::build_test_app_with_state(
        home.path(),
        AppConfig::default(),
        CredentialsConfig::default(),
    )
    .await;
    let pool = state.pool();
    let usage = Arc::new(ServiceUsageStore::new(pool.clone()));
    let mock = support::signed::serve(Router::new()
        .route("/search", get(|| async { Json(json!({"web":{"results":[]}})) }))
        .route("/reject", get(|| async { axum::http::StatusCode::TOO_MANY_REQUESTS }))
        .route("/image", post(|| async { Json(json!({
            "usageMetadata": {"promptTokenCount":100,"candidatesTokenCount":1130,
                "thoughtsTokenCount":20,"candidatesTokensDetails":[
                    {"modality":"TEXT","tokenCount":10},{"modality":"IMAGE","tokenCount":1120}]},
            "candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"aW1hZ2U="}}]}}]
        })) }))
        .route("/image_failure", post(|| async { Json(json!({
            "usageMetadata": {"promptTokenCount":100,"candidatesTokenCount":1130,
                "thoughtsTokenCount":20,"candidatesTokensDetails":[
                    {"modality":"TEXT","tokenCount":10},{"modality":"IMAGE","tokenCount":1120}]}
        })) }))
        .route("/jev", post(|Json(body): Json<Value>| async move {
            let answers = body["questions"].as_object().unwrap().keys()
                .map(|key| (key.clone(), json!({"type":"noul","noul":0.9})))
                .collect::<serde_json::Map<_,_>>();
            if body["state"]["query"] == "priced" {
                Json(json!({"answers":answers,"model":"jev-1.13.0","usage":{"input_tokens":1000}}))
            } else {
                Json(json!({"answers":answers}))
            }
        }))
    ).await;
    let search = WebSearchTool::new(format!("{mock}/search"), Some("fixture-secret".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_min_interval(Duration::ZERO)
        .with_usage_store(usage.clone());
    assert!(search.execute(json!({})).await.is_err());
    search
        .execute(json!({"queries":["one","two","one"]}))
        .await
        .unwrap();
    let rejected = WebSearchTool::new(format!("{mock}/reject"), Some("fixture-secret".into()))
        .with_allowed_hosts(vec!["127.0.0.1".into()])
        .with_usage_store(usage.clone());
    assert!(rejected
        .execute(json!({"query":"rate limited"}))
        .await
        .is_err());
    let request = |name: &str| -> ImageRequest {
        serde_json::from_value(json!({"prompt":"cat","name":name})).unwrap()
    };
    let image = ImageGenerator::new(Some("fixture-secret".into()), home.path().join("images"))
        .with_endpoint(format!("{mock}/image"))
        .with_usage_store(usage.clone());
    image.generate(request("cat"), None).await.unwrap();
    let failed_image =
        ImageGenerator::new(Some("fixture-secret".into()), home.path().join("images"))
            .with_endpoint(format!("{mock}/image_failure"))
            .with_usage_store(usage.clone());
    assert!(failed_image
        .generate(request("failed"), None)
        .await
        .is_err());
    let jev = JevClient::with_endpoint("fixture-secret", format!("{mock}/jev"))
        .unwrap()
        .with_usage_store(usage.clone());
    let candidates = vec!["I live in Seoul".to_owned()];
    for query in ["Where do I live?", "priced"] {
        assert_eq!(jev.rank(query, &candidates).await.unwrap(), vec![0.9]);
    }
    usage.record("brave", "web_search", Some(0.005)).await;
    sqlx::query("INSERT INTO service_usage(service, operation, estimated_cost_usd, created_at) VALUES ('brave','web_search',10,'2000-01-01T00:00:00Z')")
        .execute(pool.as_ref()).await.unwrap();

    let base = support::signed::serve(app).await;
    let report: Value = reqwest::get(format!("{base}/api/metrics?range=24h&tzOffsetMinutes=540"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let services = report["services"].as_array().unwrap();
    let gemini = services.iter().find(|s| s["service"] == "gemini").unwrap();
    let expected_image = (100.0 * 0.5 + 30.0 * 3.0 + 1120.0 * 60.0) / 1_000_000.0;
    assert!(
        (gemini["costUsd"].as_f64().unwrap() - 2.0 * expected_image).abs() < 1e-10,
        "{report}"
    );
    assert_eq!(gemini["requests"], 2);
    assert_eq!(report["totals"]["unpricedServiceRequests"], 3, "{report}");
    let total = report["totals"]["estimatedCostUsd"].as_f64().unwrap();
    assert!(
        (total - 2.0 * expected_image - 0.005 - 0.000042).abs() < 1e-10,
        "{report}"
    );
    let timeline_cost: f64 = report["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["costUsd"].as_f64().unwrap())
        .sum();
    assert!((timeline_cost - total).abs() < 1e-10);
    assert_eq!(report["totals"]["llmCalls"], 0);
    let artifact = serde_json::to_string_pretty(&report).unwrap();
    assert!(!artifact.contains("fixture-secret"));
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("service-metrics.json"),
        artifact,
    )
    .unwrap();
}
