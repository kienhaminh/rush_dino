use crate::support;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

#[derive(Clone, Default)]
struct Mock {
    codex: Arc<AtomicUsize>,
    claude: Arc<AtomicUsize>,
    failure: Arc<AtomicUsize>,
}

async fn codex(State(mock): State<Mock>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
    mock.codex.fetch_add(1, Ordering::SeqCst);
    assert!(headers.get("authorization").is_some());
    assert!(headers.get("chatgpt-account-id").is_some());
    if mock.failure.load(Ordering::SeqCst) != 0 {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"fixture-secret should never leak"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({"plan_type":"plus", "rate_limit":{
            "primary_window":{"used_percent":25.5,"limit_window_seconds":18000,"reset_at":4102444800_i64},
            "secondary_window":{"used_percent":100,"limit_window_seconds":604800,"reset_at":4102444800_i64}
        }, "credits":{"has_credits":true, "unlimited":false, "balance":"125.5"},
        "additional_rate_limits":[{"limit_name":"Fast", "metered_feature":"fast", "rate_limit":{
            "primary_window":{"used_percent":10,"limit_window_seconds":18000,"reset_at":4102444800_i64}
        }}]})),
    )
}

async fn claude(State(mock): State<Mock>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
    mock.claude.fetch_add(1, Ordering::SeqCst);
    assert!(headers.get("authorization").is_some());
    assert!(headers.get("anthropic-beta").is_some());
    if mock.failure.load(Ordering::SeqCst) != 0 {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":"fixture-secret should never leak"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "five_hour":{"utilization":40,"resets_at":"2100-01-01T00:00:00Z"},
            "seven_day":{"utilization":0,"resets_at":"2100-01-01T00:00:00Z"},
            "seven_day_opus":{"utilization":80,"resets_at":"2100-01-01T00:00:00Z"},
            "seven_day_sonnet":null,
            "seven_day_bad":{"utilization":150,"resets_at":null},
            "extra_usage":{"is_enabled":true,"used_credits":1500,"monthly_limit":5000}
        })),
    )
}

fn jwt(account: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let payload = json!({"https://api.openai.com/auth":{"chatgpt_account_id":account}});
    format!(
        "header.{}.signature",
        URL_SAFE_NO_PAD.encode(payload.to_string())
    )
}

async fn report(base: &str) -> Value {
    reqwest::get(format!("{base}/api/metrics?range=7d"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn provider_usage(base: &str) -> Value {
    reqwest::get(format!("{base}/api/providers/usage"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn subscriptions_report_remote_quota_cache_failures_and_account_changes() {
    let mock = Mock::default();
    let remote = support::signed::serve(
        Router::new()
            .route("/api/codex/usage", get(codex))
            .route("/api/oauth/usage", get(claude))
            .with_state(mock.clone()),
    )
    .await;
    let home = tempfile::tempdir().unwrap();
    let profile = |id: &str, provider_kind, auth_method| ProviderProfile {
        id: id.into(),
        name: id.into(),
        provider_kind,
        auth_method,
        base_url: Some(remote.clone()),
    };
    let mut config = AppConfig {
        profiles: vec![
            profile("codex-plan", Provider::OpenAI, AuthMethod::OAuth),
            profile("claude-plan", Provider::Anthropic, AuthMethod::OAuth),
            profile("not-connected", Provider::Anthropic, AuthMethod::OAuth),
            profile("api-key", Provider::Anthropic, AuthMethod::ApiKey),
        ],
        ..Default::default()
    };
    config.local_clis.discover_system_paths = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "codex-plan".into(),
        ProfileSecrets {
            access_token: Some(jwt("fixture-account")),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "claude-plan".into(),
        ProfileSecrets {
            access_token: Some("fixture-secret".into()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "api-key".into(),
        ProfileSecrets {
            api_key: Some("fixture-secret-api".into()),
            ..Default::default()
        },
    );
    let (app, state) =
        support::build_test_app_with_state(home.path(), config, credentials.clone()).await;
    let base = support::signed::serve(app).await;
    let _refresh =
        state.spawn_subscription_refresh_for_tests(std::time::Duration::from_millis(250));
    wait_for_background_snapshot(&state, &mock, 1).await;
    let initial = report(&base).await;
    let usage = provider_usage(&base).await;
    let usage_profiles = usage.as_array().expect("provider usage is a JSON array");
    // A Claude sign-in never made beside the signed-in one is a leftover, not a second account.
    assert_eq!(usage_profiles.len(), 2, "{usage}");
    assert!(!usage_profiles
        .iter()
        .any(|p| p["profileId"] == "not-connected"));
    let plans = initial["subscriptions"]
        .as_array()
        .expect("subscription profiles");
    assert_eq!(plans.len(), 2, "{initial}");
    let openai = plans
        .iter()
        .find(|p| p["profileId"] == "codex-plan")
        .unwrap();
    assert_eq!(openai["status"], "available", "{initial}");
    assert_eq!(openai["planType"], "plus");
    assert_eq!(openai["windows"][0]["usedPercent"], 25.5);
    assert_eq!(openai["windows"][1]["usedPercent"], 100.0);
    assert!(openai["windows"].as_array().unwrap().len() >= 3);
    assert_eq!(openai["credits"]["balance"], 125.5);
    assert_eq!(openai["credits"]["unit"], "credits");
    let anthropic = plans
        .iter()
        .find(|p| p["profileId"] == "claude-plan")
        .unwrap();
    assert_eq!(
        anthropic["windows"].as_array().unwrap().len(),
        3,
        "{anthropic}"
    );
    assert_eq!(anthropic["credits"]["used"], 15.0);
    assert_eq!(anthropic["credits"]["limit"], 50.0);
    assert_eq!(anthropic["credits"]["unit"], "usd");
    assert!(!plans.iter().any(|p| p["profileId"] == "not-connected"));
    assert_eq!(
        initial["totals"]["llmCalls"], 0,
        "quota reads must not use inference"
    );
    report(&base).await;
    assert_eq!(mock.codex.load(Ordering::SeqCst), 1, "cache quota reads");
    assert_eq!(mock.claude.load(Ordering::SeqCst), 1);

    mock.failure.store(1, Ordering::SeqCst);
    sqlx::query("UPDATE subscription_quota_cache SET attempted_at = 0")
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    wait_for_background_snapshot(&state, &mock, 2).await;
    let stale = report(&base).await;
    let old = stale["subscriptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["profileId"] == "codex-plan")
        .unwrap();
    assert_eq!(old["status"], "stale", "{stale}");
    assert_eq!(
        old["windows"][0]["usedPercent"], 25.5,
        "preserve last observation on failure"
    );
    report(&base).await;
    assert_eq!(mock.codex.load(Ordering::SeqCst), 2, "backoff failed reads");

    credentials
        .profiles
        .get_mut("codex-plan")
        .unwrap()
        .access_token = Some(jwt("another-account"));
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let changed = report(&base).await;
    let new_account = changed["subscriptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["profileId"] == "codex-plan")
        .unwrap();
    assert_eq!(new_account["status"], "unavailable");
    assert_eq!(
        new_account["windows"].as_array().unwrap().len(),
        0,
        "never show old account quota"
    );
    let artifact = json!({"initial":initial,"stale":stale,"changedAccount":changed});
    let output = serde_json::to_string_pretty(&artifact).unwrap();
    assert!(!output.contains("fixture-secret"));
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("subscription-metrics.json"),
        output,
    )
    .unwrap();
}

#[tokio::test]
async fn an_expired_sign_in_turns_the_last_reading_stale_with_the_reason() {
    let mock = Mock::default();
    let remote = support::signed::serve(
        Router::new()
            .route("/api/oauth/usage", get(claude))
            .with_state(mock.clone()),
    )
    .await;
    let home = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        profiles: vec![ProviderProfile {
            id: "claude-plan".into(),
            name: "Claude Code".into(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::OAuth,
            base_url: Some(remote.clone()),
        }],
        ..Default::default()
    };
    config.local_clis.discover_system_paths = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "claude-plan".into(),
        ProfileSecrets {
            access_token: Some("fixture-secret".into()),
            ..Default::default()
        },
    );
    let (app, state) =
        support::build_test_app_with_state(home.path(), config, credentials.clone()).await;
    let base = support::signed::serve(app).await;
    let _refresh =
        state.spawn_subscription_refresh_for_tests(std::time::Duration::from_millis(250));
    wait_for_cache_row(&state, "observed_at IS NOT NULL").await;
    let fresh = provider_usage(&base).await;
    assert_eq!(fresh[0]["status"], "available", "{fresh}");

    // The stored token expires and cannot be refreshed; the token itself is unchanged, so
    // the cached reading still matches it.
    let secrets = credentials.profiles.get_mut("claude-plan").unwrap();
    secrets.token_expires_at = Some(1);
    secrets.refresh_token = None;
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    wait_for_cache_row(&state, "last_error IS NOT NULL").await;

    let expired = provider_usage(&base).await;
    let plan = &expired[0];
    assert_eq!(plan["status"], "stale", "{expired}");
    let error = plan["error"].as_str().unwrap_or_default();
    assert!(error.contains("Sign in again"), "{expired}");
    assert_eq!(
        plan["windows"].as_array().unwrap().len(),
        3,
        "the last reading stays, marked out of date"
    );
    assert_eq!(
        mock.claude.load(Ordering::SeqCst),
        1,
        "an expired token is never sent"
    );
    assert!(!expired.to_string().contains("fixture-secret"));
}

async fn wait_for_cache_row(state: &rushdino_server::AppState, condition: &str) {
    let sql = format!("SELECT COUNT(*) FROM subscription_quota_cache WHERE {condition}");
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let rows: i64 = sqlx::query_scalar(&sql)
                .fetch_one(state.pool().as_ref())
                .await
                .unwrap();
            if rows > 0 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no quota cache row where {condition}"));
}

#[tokio::test]
async fn provider_usage_is_empty_without_oauth_profiles() {
    let home = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();
    config.profiles.clear();
    let (app, _) =
        support::build_test_app_with_state(home.path(), config, CredentialsConfig::default()).await;
    let base = support::signed::serve(app).await;

    let usage = provider_usage(&base).await;

    assert_eq!(usage, json!([]));
}

async fn wait_for_background_snapshot(
    state: &rushdino_server::AppState,
    mock: &Mock,
    attempts: usize,
) {
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let completed: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM subscription_quota_cache WHERE observed_at IS NOT NULL AND (? = 1 OR last_error IS NOT NULL)",
            )
            .bind(attempts as i64)
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
            if mock.codex.load(Ordering::SeqCst) >= attempts
                && mock.claude.load(Ordering::SeqCst) >= attempts
                && completed == 2
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("quota must refresh without a Metrics HTTP request");
}
