use axum::{body::Body, http::Request, routing::get, Router};
use tower::ServiceExt;

use super::*;

async fn allowed_origin(config: &AppConfig, origin: &str) -> Option<String> {
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .layer(cors_layer(config));
    let response = app
        .oneshot(
            Request::get("/")
                .header("origin", origin)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    response
        .headers()
        .get("access-control-allow-origin")
        .map(|v| v.to_str().unwrap().to_owned())
}

#[tokio::test]
async fn the_retired_web_dev_origin_gets_no_cross_origin_access() {
    let mut config = AppConfig::default();
    assert!(!config
        .security
        .allowed_origins
        .iter()
        .any(|o| o.contains(":3000")));
    assert_eq!(allowed_origin(&config, "http://localhost:3000").await, None);

    config.security.allowed_origins.clear();
    assert_eq!(
        allowed_origin(&config, "http://localhost:3000").await,
        None,
        "empty list"
    );
    config.security.allowed_origins = vec!["not an origin\n".to_owned()];
    assert_eq!(
        allowed_origin(&config, "http://localhost:3000").await,
        None,
        "unparseable list"
    );

    config.security.allowed_origins = vec!["https://ops.example".to_owned()];
    assert_eq!(
        allowed_origin(&config, "https://ops.example")
            .await
            .as_deref(),
        Some("https://ops.example")
    );
}
