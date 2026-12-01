use crate::support::{self, signed};
use chrono::DateTime;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::Value;
use std::time::Duration;

const SECRET: &str = "host-metrics-test-secret";

#[tokio::test]
async fn host_metrics_are_authenticated_and_report_server_values() {
    let home = tempfile::tempdir().expect("create temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create runtime home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load test config");
    config.profiles = vec![ProviderProfile {
        id: "offline-openai".to_owned(),
        name: "Offline OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some("http://127.0.0.1:9/v1".to_owned()),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline-openai".to_owned(),
        model: "fixture-model".to_owned(),
    });
    let (app, _) = support::build_test_app_with_state(
        home.path(),
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            profiles: [(
                "offline-openai".to_owned(),
                ProfileSecrets {
                    access_token: Some("fixture-key".to_owned()),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        },
    )
    .await;

    let server = signed::OwnedServer::start(app).await;
    let unauthorized = reqwest::get(format!("{}/api/system/host-metrics", server.base))
        .await
        .expect("request host metrics without authorization");
    assert_eq!(unauthorized.status(), reqwest::StatusCode::UNAUTHORIZED);

    let api = signed::Signed::new(server.base.clone(), SECRET);
    let first: Value = api.get("/api/system/host-metrics").await;
    assert!(
        first["cpuUsagePercent"].is_null(),
        "first CPU sample needs a baseline: {first}"
    );
    assert!(
        first["memoryTotalBytes"]
            .as_u64()
            .is_some_and(|value| value > 0),
        "{first}"
    );
    assert!(first["memoryUsedBytes"].as_u64().is_some(), "{first}");
    assert!(first["uptimeSecs"].as_u64().is_some(), "{first}");
    let sampled_at = first["sampledAt"].as_str().expect("sample timestamp");
    DateTime::parse_from_rfc3339(sampled_at).expect("RFC 3339 sample timestamp");

    match (
        first["swapUsedBytes"].as_u64(),
        first["swapTotalBytes"].as_u64(),
    ) {
        (Some(used), Some(total)) => assert!(used <= total, "{first}"),
        (None, None) => {}
        values => panic!("swap values should be available together: {values:?}; {first}"),
    }

    tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(25)).await;
    let second: Value = api.get("/api/system/host-metrics").await;
    if sysinfo::IS_SUPPORTED_SYSTEM {
        let cpu = second["cpuUsagePercent"]
            .as_f64()
            .expect("CPU sample after the baseline interval");
        assert!((0.0..=100.0).contains(&cpu), "{second}");
    } else {
        assert!(second["cpuUsagePercent"].is_null(), "{second}");
    }
    let memory_used = second["memoryUsedBytes"].as_u64().expect("used memory");
    let memory_total = second["memoryTotalBytes"].as_u64().expect("total memory");
    assert!(memory_used <= memory_total, "{second}");
}
