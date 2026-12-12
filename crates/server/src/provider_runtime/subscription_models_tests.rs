use super::*;
use axum::{
    http::{HeaderMap, StatusCode},
    routing::get,
    Router,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn profile(id: &str, kind: Provider, base: String) -> ProviderProfile {
    ProviderProfile {
        id: id.into(),
        name: id.into(),
        provider_kind: kind,
        auth_method: AuthMethod::OAuth,
        base_url: Some(base),
    }
}

#[tokio::test]
async fn account_lists_are_scoped_to_profile_and_token_and_fail_closed() {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new().route("/v1/models", get({
        let calls = calls.clone();
        move |headers: HeaderMap| {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                match auth {
                    "Bearer one" => (StatusCode::OK, r#"{"models":[{"slug":"gpt-6.2-astra","visibility":"list"},{"slug":"gpt-6.2-sol","visibility":"list","is_default":true},{"slug":"gpt-6.3-astra","visibility":"hide"},{"slug":"gpt-6-luna","visibility":"list","is_default":true}]}"#),
                    "Bearer two" => (StatusCode::OK, r#"{"models":[{"slug":"gpt-6.3-astra","visibility":"list"}]}"#),
                    "Bearer scope" => (StatusCode::FORBIDDEN, r#"{"error":{"code":"insufficient_scope"}}"#),
                    "Bearer absent" => (StatusCode::NOT_FOUND, ""),
                    "Bearer empty" => (StatusCode::OK, r#"{"models":[]}"#),
                    _ => (StatusCode::UNAUTHORIZED, ""),
                }
            }
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let cache = SubscriptionModelsCache::default();
    let first = profile("first", Provider::OpenAI, base.clone());
    let expected =
        SubscriptionModelsOutcome::Available(vec!["gpt-6.2-sol".into(), "gpt-6.2-astra".into()]);
    assert_eq!(cache.models(&first, "one").await.unwrap(), expected);
    assert_eq!(cache.models(&first, "one").await.unwrap(), expected);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        cache.models(&first, "two").await.unwrap(),
        SubscriptionModelsOutcome::Available(vec!["gpt-6.3-astra".into()])
    );
    assert_eq!(
        cache
            .models(
                &profile("second", Provider::OpenAI, format!("{base}/v1")),
                "one"
            )
            .await
            .unwrap(),
        expected
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        cache.models(&first, "scope").await.unwrap(),
        SubscriptionModelsOutcome::Unsupported(UnsupportedReason::InsufficientScope)
    );
    assert_eq!(
        cache.models(&first, "absent").await.unwrap(),
        SubscriptionModelsOutcome::Unsupported(UnsupportedReason::Endpoint)
    );
    assert!(cache.models(&first, "empty").await.is_err());
    assert!(cache.models(&first, "bad").await.is_err());
    server.abort();
}

#[tokio::test]
async fn anthropic_pages_are_combined_in_server_order_and_redirects_are_rejected() {
    let app = Router::new().route(
        "/v1/models",
        get(
            |headers: HeaderMap,
             query: axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                assert_eq!(headers.get("anthropic-version").unwrap(), "2023-06-01");
                assert_eq!(headers.get("anthropic-beta").unwrap(), "oauth-2025-04-20");
                if headers.get("authorization").unwrap() == "Bearer redirect" {
                    return (
                        StatusCode::FOUND,
                        [("location", "https://example.com/")],
                        "",
                    );
                }
                if query.get("after_id").is_none() {
                    (
                        StatusCode::OK,
                        [("location", "")],
                        r#"{"data":[{"id":"new"}],"has_more":true,"last_id":"new"}"#,
                    )
                } else {
                    (
                        StatusCode::OK,
                        [("location", "")],
                        r#"{"data":[{"id":"old"}],"has_more":false}"#,
                    )
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let cache = SubscriptionModelsCache::default();
    let profile = profile("anthropic", Provider::Anthropic, base);
    assert_eq!(
        cache.models(&profile, "one").await.unwrap(),
        SubscriptionModelsOutcome::Available(vec!["new".into(), "old".into()])
    );
    assert!(cache.models(&profile, "redirect").await.is_err());
    server.abort();
}

#[test]
fn arbitrary_endpoint_is_never_used() {
    let bad = profile("unsafe", Provider::OpenAI, "https://example.com".into());
    assert!(endpoint(&bad).is_err());
}

#[tokio::test]
async fn offline_and_real_hosts_are_distinct_from_available_models() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let cache = SubscriptionModelsCache::default();
    let mock = profile("offline", Provider::OpenAI, endpoint);
    assert_eq!(
        cache.models(&mock, "dummy").await.unwrap(),
        SubscriptionModelsOutcome::Offline
    );

    let mut official = mock;
    official.base_url = None;
    assert_eq!(
        cache.models(&official, "dummy").await.unwrap(),
        SubscriptionModelsOutcome::Unsupported(UnsupportedReason::Endpoint)
    );
}
