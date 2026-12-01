use crate::support::{self, mock_provider, signed::Signed};

use chrono::{Duration, Utc};
use reqwest::{Method, StatusCode};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    models::Role,
};
use serde_json::json;
use sqlx::SqlitePool;

const OPERATOR_SECRET: &str = "mock-provider-operator-secret";

async fn create_conversation(api: &Signed, title: &str) -> String {
    let response = api
        .post(
            "/api/conversations",
            json!({"source": "session", "title": title}),
        )
        .await;
    response["id"].as_str().expect("conversation id").to_owned()
}

async fn seed_history(pool: &SqlitePool, conversation_id: &str, exchanges: usize) -> Vec<String> {
    let start = Utc::now();
    let mut ids = Vec::new();
    for exchange in 0..exchanges {
        for (offset, role, content) in [
            (
                0,
                Role::User,
                format!("question {exchange}: details worth preserving"),
            ),
            (
                1,
                Role::Assistant,
                format!("answer {exchange}: result of the earlier work"),
            ),
        ] {
            let id = uuid::Uuid::new_v4().to_string();
            let created_at =
                (start + Duration::milliseconds((exchange * 2 + offset) as i64)).to_rfc3339();
            sqlx::query(
                "INSERT INTO messages (id, conversation_id, role, content, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .bind(&id)
            .bind(conversation_id)
            .bind(match role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::System => "system",
                Role::Tool => "tool",
            })
            .bind(content)
            .bind(created_at)
            .execute(pool)
            .await
            .expect("seed conversation message");
            ids.push(id);
        }
    }
    ids
}

async fn stored_message_ids(pool: &SqlitePool, conversation_id: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC")
        .bind(conversation_id)
        .fetch_all(pool)
        .await
        .expect("read transcript ids")
}

#[tokio::test]
async fn manual_compaction_persists_context_without_changing_the_transcript() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = mock_provider::Mock::new("summary of the earlier exchanges".to_owned());
    let mock_requests = mock.requests.clone();
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let conversation_id = create_conversation(&api, "Compaction").await;
    let before = seed_history(state.pool().as_ref(), &conversation_id, 3).await;

    let (status, result) = api
        .call(
            Method::POST,
            &format!("/api/conversations/{conversation_id}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result, json!({"status": "compacted"}));
    assert_eq!(
        stored_message_ids(state.pool().as_ref(), &conversation_id).await,
        before
    );

    let (summary, cursor, model): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT context_summary, context_start_id, context_model FROM conversations WHERE id = ?1",
        )
        .bind(&conversation_id)
        .fetch_one(state.pool().as_ref())
        .await
        .expect("read compacted context");
    assert_eq!(summary.as_deref(), Some("summary of the earlier exchanges"));
    assert_eq!(cursor.as_deref(), before.get(4).map(String::as_str));
    assert_eq!(model.as_deref(), Some("openai/gpt-6.2-sol"));
    assert_eq!(mock_requests.lock().unwrap().len(), 1, "one summary call");
    let pool = state.pool();
    let compaction_spans = support::eventually(
        || async {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM trace_spans WHERE conversation_id = ?1 \
                 AND kind = 'llm_call' AND json_extract(attributes_json, '$.purpose') = 'compaction'",
            )
            .bind(&conversation_id)
            .fetch_one(pool.as_ref())
            .await
            .expect("read manual compaction trace")
        },
        |count| *count > 0,
    )
    .await;
    assert_eq!(compaction_spans, 1, "manual summary is traced");

    // The next turn must receive the saved summary and the retained latest exchange.
    api.turn(&conversation_id, "follow-up question").await;
    let requests = mock_requests.lock().unwrap();
    let prompt = requests
        .iter()
        .rev()
        .filter_map(|request| {
            request
                .get("messages")
                .or_else(|| request.get("input"))?
                .as_array()
        })
        .find(|messages| {
            messages.iter().any(|message| {
                support::tool_llm::strip_sent_header(&support::text_of(message))
                    == "follow-up question"
            })
        })
        .expect("follow-up provider request with the actual user message");
    assert!(
        prompt.iter().any(|message| {
            support::text_of(message).contains("summary of the earlier exchanges")
        })
    );
    assert!(
        prompt
            .iter()
            .any(|message| support::text_of(message)
                .contains("question 2: details worth preserving"))
    );
    assert!(
        prompt
            .iter()
            .any(|message| support::text_of(message)
                .contains("answer 2: result of the earlier work"))
    );
    support::server::write_artifact(
        "manual_compaction.json",
        &json!({
            "response": result,
            "transcriptIds": before,
            "contextSummary": summary,
            "contextCursor": cursor,
            "contextModel": model,
            "followUpUsesSummary": true,
            "followUpRetainsLatestExchange": true,
            "compactionTraceSpans": compaction_spans,
        }),
    );
}

#[tokio::test]
async fn manual_compaction_is_a_no_op_when_only_the_latest_exchange_exists() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = mock_provider::Mock::new("should not be requested".to_owned());
    let requests = mock.requests.clone();
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let conversation_id = create_conversation(&api, "Short chat").await;
    let before = seed_history(state.pool().as_ref(), &conversation_id, 1).await;

    let (status, result) = api
        .call(
            Method::POST,
            &format!("/api/conversations/{conversation_id}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result, json!({"status": "unchanged"}));
    assert_eq!(
        stored_message_ids(state.pool().as_ref(), &conversation_id).await,
        before
    );
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn model_switch_compaction_uses_only_the_new_models_effective_history() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = mock_provider::Mock::new("summary of the new model window".to_owned());
    let requests = mock.requests.clone();
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let conversation_id = create_conversation(&api, "Model switch").await;
    let ids = seed_history(state.pool().as_ref(), &conversation_id, 10).await;
    sqlx::query(
        "UPDATE conversations SET context_model = 'old-model', context_start_id = ?1, \
         context_summary = 'summary from the prior model' WHERE id = ?2",
    )
    .bind(&ids[4])
    .bind(&conversation_id)
    .execute(state.pool().as_ref())
    .await
    .expect("seed prior model context");

    let (status, result) = api
        .call(
            Method::POST,
            &format!("/api/conversations/{conversation_id}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result, json!({"status": "compacted"}));

    let request = requests
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("summary call");
    let summary_prompt = request
        .get("input")
        .or_else(|| request.get("messages"))
        .and_then(serde_json::Value::as_array)
        .expect("summary messages")
        .iter()
        .map(support::text_of)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(summary_prompt.contains("question 2: details worth preserving"));
    assert!(!summary_prompt.contains("question 0: details worth preserving"));
    assert!(!summary_prompt.contains("question 1: details worth preserving"));
    assert!(!summary_prompt.contains("summary from the prior model"));

    let (model, summary, cursor): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT context_model, context_summary, context_start_id FROM conversations WHERE id = ?1",
        )
        .bind(&conversation_id)
        .fetch_one(state.pool().as_ref())
        .await
        .expect("read new model context");
    assert_eq!(model.as_deref(), Some("openai/gpt-6.2-sol"));
    assert_eq!(summary.as_deref(), Some("summary of the new model window"));
    assert_eq!(cursor.as_deref(), ids.get(14).map(String::as_str));
}

#[tokio::test]
async fn manual_compaction_requires_operator_authentication() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, state) = mock_provider::setup_with_state(
        home.path(),
        mock_provider::Mock::new("summary".to_owned()),
    )
    .await;
    let conversation_id = create_conversation(&api, "Auth").await;
    let response = reqwest::Client::new()
        .post(format!(
            "{}/api/conversations/{conversation_id}/compact",
            api.base
        ))
        .json(&json!({}))
        .send()
        .await;
    assert_eq!(
        response.expect("unauthenticated request").status(),
        StatusCode::UNAUTHORIZED
    );

    let ids = stored_message_ids(state.pool().as_ref(), &conversation_id).await;
    assert!(ids.is_empty());
}

#[tokio::test]
async fn manual_compaction_refuses_a_conversation_with_a_live_run() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = mock_provider::Mock::new("should not be requested".to_owned());
    let requests = mock.requests.clone();
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let conversation_id = create_conversation(&api, "Busy chat").await;
    seed_history(state.pool().as_ref(), &conversation_id, 3).await;
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, conversation_id, title, provider, model, \
         policy_decision, approval_state, sandbox_state, effective_scope, created_at, updated_at) \
         VALUES ('live-run', 'assistant', 'running', ?1, 'Live run', 'openai', 'gpt-6.2-astra', \
                 'allow', 'not_required', 'unknown', 'workspace', ?2, ?2)",
    )
    .bind(&conversation_id)
    .bind(now)
    .execute(state.pool().as_ref())
    .await
    .expect("seed active run");

    let (status, result) = api
        .call(
            Method::POST,
            &format!("/api/conversations/{conversation_id}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert!(result["error"].as_str().is_some(), "{result}");
    assert!(requests.lock().unwrap().is_empty());
    let summary: Option<String> =
        sqlx::query_scalar("SELECT context_summary FROM conversations WHERE id = ?1")
            .bind(&conversation_id)
            .fetch_one(state.pool().as_ref())
            .await
            .expect("read unchanged context");
    assert_eq!(summary, None);
}

async fn failing_completion() -> (StatusCode, String) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "provider unavailable".to_owned(),
    )
}

#[tokio::test]
async fn a_provider_failure_leaves_the_context_cursor_and_transcript_unchanged() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("initialize test home");
    let mock_base = support::signed::serve(
        axum::Router::new().route("/v1/responses", axum::routing::post(failing_completion)),
    )
    .await;
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load test config");
    config.profiles = vec![ProviderProfile {
        id: "failure-mock".to_owned(),
        name: "failure-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("failure-mock", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig {
        api_secret: Some(OPERATOR_SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "failure-mock".into(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let api = Signed::new(support::signed::serve(app).await, OPERATOR_SECRET);
    let conversation_id = create_conversation(&api, "Failure").await;
    let pool = state.pool();
    let before = seed_history(&pool, &conversation_id, 3).await;

    let (status, result) = api
        .call(
            Method::POST,
            &format!("/api/conversations/{conversation_id}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{result}");
    assert!(result["error"].as_str().is_some(), "{result}");
    assert_eq!(stored_message_ids(&pool, &conversation_id).await, before);
    let (summary, cursor): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT context_summary, context_start_id FROM conversations WHERE id = ?1")
            .bind(&conversation_id)
            .fetch_one(pool.as_ref())
            .await
            .expect("read failed context");
    assert_eq!(summary, None);
    assert_eq!(cursor, None);
}
