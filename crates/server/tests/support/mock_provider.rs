//! Mock OpenAI-compatible provider and seeded Project runs for HTTP E2E tests.
//!
//! The mock streams `content` as one completion, records every request body,
//! returns 429 while `failing` is set and can hold calls behind a gate.
use super::{signed, signed::Signed};

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use axum::{
    extract::State,
    http::StatusCode as HttpStatus,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::sync::Notify;

pub const SECRET: &str = "learning-review-operator-secret";
pub const MODEL: &str = "gpt-6-astra";

type Requests = Arc<Mutex<Vec<Value>>>;

#[derive(Clone)]
pub struct Mock {
    pub requests: Requests,
    pub content: Arc<Mutex<String>>,
    pub failing: Arc<AtomicBool>,
    pub entered: Option<Arc<Notify>>,
    pub release: Option<Arc<Notify>>,
}

impl Mock {
    pub fn new(content: String) -> Self {
        Self {
            requests: Arc::default(),
            content: Arc::new(Mutex::new(content)),
            failing: Arc::default(),
            entered: None,
            release: None,
        }
    }

    /// Holds each completion until `release` is notified, after notifying `entered`.
    pub fn gated(content: String) -> Self {
        Self {
            entered: Some(Arc::new(Notify::new())),
            release: Some(Arc::new(Notify::new())),
            ..Self::new(content)
        }
    }
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    mock.requests.lock().unwrap().push(body);
    if mock.failing.load(Ordering::Relaxed) {
        return (HttpStatus::TOO_MANY_REQUESTS, "slow down").into_response();
    }
    let gate = mock.entered.clone().zip(mock.release.clone());
    if let Some((entered, release)) = gate {
        entered.notify_one();
        release.notified().await;
    }
    let content = mock.content.lock().unwrap().clone();
    let chunk =
        json!({"choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]});
    let usage = json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50, "total_tokens": 150}});
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

fn test_config(home: &Path, llm: &str) -> AppConfig {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "learning-mock".to_owned(),
        name: "learning-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{llm}/v1")),
    }];
    config.security.hmac_auth_enabled = true;
    config
}

pub async fn setup(home: &Path, mock: Mock) -> (Signed, sqlx::SqlitePool) {
    let llm = signed::serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock),
    )
    .await;
    let config = test_config(home, &llm);
    let (app, state) = super::build_test_app_with_state(
        home,
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            profiles: [(
                "learning-mock".to_owned(),
                ProfileSecrets {
                    api_key: Some("learning-provider-test-key".to_owned()),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        },
    )
    .await;
    (
        Signed::new(signed::serve(app).await, SECRET),
        state.pool().as_ref().clone(),
    )
}

pub async fn seed_project_conversation(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    title: &str,
) -> String {
    let conversation_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) \
         VALUES (?1,?2,'user','local','desktop',?3,?4,?4)",
    )
    .bind(&conversation_id)
    .bind(title)
    .bind(project_id)
    .bind(now)
    .execute(pool)
    .await
    .expect("seed Project-owned user conversation");
    conversation_id
}

pub async fn project_conversation(
    api: &Signed,
    pool: &sqlx::SqlitePool,
    name: &str,
) -> (String, String) {
    let project = api.post("/api/projects", json!({"name": name})).await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let conversation_id = seed_project_conversation(pool, &project_id, name).await;
    (project_id, conversation_id)
}

pub async fn seed_run(
    pool: &sqlx::SqlitePool,
    project: &str,
    conversation: &str,
    id: &str,
    input: &str,
    output: &str,
) {
    let created = chrono::Utc::now().to_rfc3339();
    let trace_id = format!("trace-{id}");
    let epoch_id = "learning-epoch";
    sqlx::query(
        "INSERT OR IGNORE INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at) \
         VALUES (?1,'learning-epoch-digest','{\"l1_static\":\"\",\"l2_slow\":\"\",\"l3_fast\":\"\",\"pinned\":\"\"}','[]','learning-tool-digest',?2)",
    )
    .bind(epoch_id)
    .bind(&created)
    .execute(pool)
    .await
    .expect("seed immutable prompt epoch");
    sqlx::query(
        "INSERT INTO runtime_runs (id,kind,state,source,conversation_id,title,input_text,output_text, \
         provider,model,trace_id,created_at,completed_at,updated_at) \
         VALUES (?1,'assistant','completed',NULL,?2,'learning fixture',?3,?4,'openai', \
         'learning-fixture-model',?5,?6,?6,?6)",
    )
    .bind(id)
    .bind(conversation)
    .bind(input)
    .bind(output)
    .bind(&trace_id)
    .bind(&created)
    .execute(pool)
    .await
    .expect("seed completed assistant run");
    sqlx::query(
        "INSERT INTO trace_spans (span_id,trace_id,parent_span_id,kind,name,status,conversation_id, \
         project_id,epoch_id,started_at,created_at) VALUES (?1,?2,NULL,'request', \
         'request','ok',?3,?4,?5,?6,?6)",
    )
    .bind(&trace_id)
    .bind(&trace_id)
    .bind(conversation)
    .bind(project)
    .bind(epoch_id)
    .bind(&created)
    .execute(pool)
    .await
    .expect("seed root assistant trace");
}
