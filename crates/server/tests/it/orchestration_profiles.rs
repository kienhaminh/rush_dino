use crate::support;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use tower::ServiceExt;

#[tokio::test]
async fn pilot_reads_fail_closed_without_operator_authentication() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![]).await;
    for path in ["/api/orchestration/profiles", "/api/orchestration/status"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("x-operator-id", "forged")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let response = app
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/api/config")
                .header("content-type", "application/json")
                .header("x-operator-id", "forged")
                .body(Body::from(r#"{"orchestration":{"pilot":null}}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn startup_rejects_missing_auth_and_nonexclusive_activation_before_workers() {
    use rushdino_common::{db, AppConfig, AppError, CredentialsConfig};
    use serde_json::json;
    use std::sync::Arc;
    for (hmac, dashboard, secret, enabled, exclusive, code) in [
        (
            false,
            false,
            Some("fixture"),
            false,
            false,
            "pilot_auth_required",
        ),
        (true, false, None, false, false, "pilot_auth_required"),
        (
            true,
            true,
            Some("fixture"),
            false,
            false,
            "pilot_auth_required",
        ),
        (
            true,
            false,
            Some("fixture"),
            true,
            false,
            "pilot_exclusive_required",
        ),
        (
            true,
            false,
            Some("fixture"),
            false,
            true,
            "pilot_exclusive_required",
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let pool = db::init_pool(&home.path().join("data.db")).await.unwrap();
        db::run_migrations(&pool).await.unwrap();
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = hmac;
        config.security.dashboard_auth_enabled = dashboard;
        config.orchestration = serde_json::from_value(json!({"pilot": {
            "version": 1, "enabled": enabled, "exclusive": exclusive, "test_mode": false,
            "workspaces": [], "scopes": [], "budgets": [], "connection_profiles": []
        }}))
        .unwrap();
        let credentials = CredentialsConfig {
            api_secret: secret.map(str::to_owned),
            ..Default::default()
        };
        let result = rushdino_server::build_app(
            Arc::new(config),
            Arc::new(credentials),
            home.path().join("config.toml"),
            home.path().join("credentials.toml"),
            Arc::new(pool),
        )
        .await;
        assert!(matches!(result, Err(AppError::PilotSetup { code: found, .. }) if found == code));
    }
}
