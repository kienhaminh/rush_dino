use crate::support;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use tower::util::ServiceExt;

#[tokio::test]
async fn brain_memory_management_e2e() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = support::signed::serve(axum::Router::new().merge(support::responses_mock::routes(
        axum::routing::post(|| async { "data: [DONE]\n\n" }),
    )))
    .await;
    let profile = ProviderProfile {
        id: "recorded".to_owned(),
        name: "Recorded OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("config");
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("recorded", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;

    for legacy_path in ["/api/system/memory-notes", "/api/system/soul-memory"] {
        let legacy_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(legacy_path)
                    .body(Body::empty())
                    .expect("legacy request"),
            )
            .await
            .expect("legacy response");
        assert_eq!(
            legacy_res.status(),
            StatusCode::NOT_FOUND,
            "{legacy_path} should be 404"
        );
    }
}
