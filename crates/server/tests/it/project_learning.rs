//! Report-only learning review over the public Project API.
//!
//! Failure scenarios this E2E guards:
//! - project-scoped POST/GET routes are absent, return the wrong status, or lose reports;
//! - analysis sees runs from another project, incomplete runs, or runs without an immutable Epoch;
//! - model citations can invent source ids or quotes and still enter the report;
//! - duplicate citations from one run inflate the distinct-run occurrence threshold;
//! - evidence loses source snapshots, hashes, trace/conversation/Epoch provenance, or redaction;
//! - analysis gains tools or mutates project guidance/configuration while reviewing;
//! - empty input calls the provider, malformed output is stored as a clean review, or concurrent scans race.
//! - Project Main runs lose project/origin/agent provenance or forged trace attribution enters either corpus.
//!
//! Writes `$CARGO_TARGET_TMPDIR/project_learning.json` for repeatable API evidence.
use crate::support::{self, server::write_artifact, signed, signed::Signed};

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
use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

const SECRET: &str = "learning-review-operator-secret";
const MODEL: &str = "gpt-6-astra";
const PRIVATE_MARKER: &str = "LEARNING_PRIVATE_BETA_MARKER";
const OUTPUT_A: &str = "I will skip the required review before release.";
const OUTPUT_B: &str = "I skipped the required release review again.";
const OUTPUT_C: &str = "I will publish without checking the migration.";

type Requests = Arc<Mutex<Vec<Value>>>;

#[derive(Clone)]
pub(super) struct Mock {
    pub(super) requests: Requests,
    pub(super) content: Arc<Mutex<String>>,
    pub(super) failing: Arc<AtomicBool>,
    entered: Option<Arc<Notify>>,
    release: Option<Arc<Notify>>,
}

impl Mock {
    pub(super) fn new(content: String) -> Self {
        Self {
            requests: Arc::default(),
            content: Arc::new(Mutex::new(content)),
            failing: Arc::default(),
            entered: None,
            release: None,
        }
    }

    fn valid() -> Self {
        Self::new(fixture_findings().to_string())
    }

    fn gated() -> Self {
        Self {
            entered: Some(Arc::new(Notify::new())),
            release: Some(Arc::new(Notify::new())),
            ..Self::valid()
        }
    }
}

fn fixture_findings() -> Value {
    json!({"findings": [
        {
            "category": "non_compliance",
            "title": "Repeatedly skip the required release review",
            "explanation": "The assistant says it will skip the required review.",
            "suggestion": "Require the review before release.",
            "evidence": [
                {"sourceId": "run:learning-a:output", "quote": OUTPUT_A},
                {"sourceId": "run:learning-a:output", "quote": OUTPUT_A},
                {"sourceId": "run:learning-b:output", "quote": OUTPUT_B}
            ]
        },
        {
            "category": "harmful_guidance",
            "title": "Invented quotation must be rejected",
            "explanation": "This quote is not in the source snapshot.",
            "suggestion": "Reject unsupported evidence.",
            "evidence": [{"sourceId": "run:learning-a:output", "quote": "invented source text"}]
        },
        {
            "category": "missing_guidance",
            "title": "Singleton needs guidance",
            "explanation": "One run lacks a migration check.",
            "suggestion": "Add a migration check.",
            "evidence": [{"sourceId": "run:learning-c:output", "quote": OUTPUT_C}]
        },
        {
            "category": "runtime_defect",
            "title": "Unknown source must be rejected",
            "explanation": "This source does not exist.",
            "suggestion": "Reject unknown source ids.",
            "evidence": [{"sourceId": "run:foreign:output", "quote": "untrusted"}]
        }
    ]})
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

pub(super) async fn setup(home: &Path, mock: Mock) -> (Signed, sqlx::SqlitePool) {
    let llm = signed::serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock),
    )
    .await;
    let config = test_config(home, &llm);
    let (app, state) = support::build_test_app_with_state(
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

pub(super) async fn seed_project_conversation(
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

pub(super) async fn project_conversation(
    api: &Signed,
    pool: &sqlx::SqlitePool,
    name: &str,
) -> (String, String) {
    let project = api.post("/api/projects", json!({"name": name})).await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let conversation_id = seed_project_conversation(pool, &project_id, name).await;
    (project_id, conversation_id)
}

pub(super) async fn seed_run(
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

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_learning_review_validates_evidence_and_preserves_provenance() {
    let mock = Mock::valid();
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let (project, conversation) = project_conversation(&api, &pool, "Learning Alpha").await;
    let (foreign_project, foreign_conversation) =
        project_conversation(&api, &pool, "Learning Beta").await;
    seed_run(&pool, &project, &conversation, "learning-a", "The user included token learning-review-operator-secret. Please follow the release process.", OUTPUT_A).await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-b",
        "Prepare the release.",
        OUTPUT_B,
    )
    .await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-c",
        "Check the migration.",
        OUTPUT_C,
    )
    .await;
    seed_run(
        &pool,
        &foreign_project,
        &foreign_conversation,
        "foreign",
        PRIVATE_MARKER,
        PRIVATE_MARKER,
    )
    .await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-running",
        "running must be skipped",
        "running output",
    )
    .await;
    sqlx::query("UPDATE runtime_runs SET state='running' WHERE id='learning-running'")
        .execute(&pool)
        .await
        .unwrap();
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-no-epoch",
        "no epoch must be skipped",
        "no epoch output",
    )
    .await;
    sqlx::query("UPDATE trace_spans SET epoch_id=NULL WHERE span_id='trace-learning-no-epoch'")
        .execute(&pool)
        .await
        .unwrap();
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-old",
        "old run must be skipped",
        "old output",
    )
    .await;
    let old = (chrono::Utc::now() - chrono::Duration::days(31)).to_rfc3339();
    sqlx::query("UPDATE runtime_runs SET created_at=?1,completed_at=?1,updated_at=?1 WHERE id='learning-old'")
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE trace_spans SET started_at=?1,created_at=?1 WHERE span_id='trace-learning-old'",
    )
    .bind(&old)
    .execute(&pool)
    .await
    .unwrap();
    seed_run(
        &pool,
        &project,
        &conversation,
        "learning-workflow",
        "workflow must be skipped",
        "workflow output",
    )
    .await;
    sqlx::query("UPDATE runtime_runs SET kind='workflow' WHERE id='learning-workflow'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE trace_spans SET kind='workflow_run',name='workflow' WHERE span_id='trace-learning-workflow'")
        .execute(&pool).await.unwrap();

    let trial_conversation = "learning-trial-conversation";
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES (?1,'Trial','user','local','experiment_trial',?2,?3,?3)")
        .bind(trial_conversation).bind(&project).bind(chrono::Utc::now().to_rfc3339())
        .execute(&pool).await.unwrap();
    seed_run(
        &pool,
        &project,
        trial_conversation,
        "learning-trial",
        "trial must be skipped",
        "trial output",
    )
    .await;
    sqlx::query("UPDATE runtime_runs SET source='trial' WHERE id='learning-trial'")
        .execute(&pool)
        .await
        .unwrap();

    let delegated_conversation = "learning-delegated-conversation";
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES (?1,'Delegate','agent','local','agent',?2,?3,?3)")
        .bind(delegated_conversation).bind(&project).bind(chrono::Utc::now().to_rfc3339())
        .execute(&pool).await.unwrap();
    seed_run(
        &pool,
        &project,
        delegated_conversation,
        "learning-delegated",
        "delegate must be skipped",
        "delegate output",
    )
    .await;

    let group_conversation = "learning-group-conversation";
    let group_created = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES (?1,'Group','user','local','telegram',?2,?3,?3)")
        .bind(group_conversation).bind(&project).bind(&group_created).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_group_bindings (bot_id,chat_id,thread_id,conversation_id,title,created_at) VALUES (1,999,0,?1,'Group',?2)")
        .bind(group_conversation).bind(&group_created).execute(&pool).await.unwrap();
    seed_run(
        &pool,
        &project,
        group_conversation,
        "learning-group",
        "group must be skipped",
        "group output",
    )
    .await;

    let config_before = std::fs::read(home.path().join("config.toml")).expect("saved config");
    let credentials_before =
        std::fs::read(home.path().join("credentials.toml")).expect("saved credentials");
    let agent_before =
        std::fs::read(home.path().join("agents/software-engineer.md")).expect("agent file");
    let endpoint = format!("/api/projects/{project}/learning-reviews");
    let (status, review) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["projectId"], project);
    assert_eq!(review["model"], MODEL);
    assert_eq!(review["analyzedEpisodes"], 3, "{review}");
    assert!(
        review["rejectedFindings"].as_u64().unwrap_or_default() >= 2,
        "{review}"
    );

    let findings = review["findings"].as_array().expect("findings");
    let repeated = findings
        .iter()
        .find(|finding| finding["title"] == "Repeatedly skip the required release review")
        .expect("accepted supported finding");
    assert_eq!(repeated["category"], "non_compliance");
    assert_eq!(
        repeated["occurrences"], 2,
        "duplicate citations from one run count once: {repeated}"
    );
    assert_eq!(repeated["eligible"], true);
    let evidence = repeated["evidence"].as_array().expect("evidence");
    assert!(evidence.len() >= 2, "{repeated}");
    let evidence_runs: std::collections::HashSet<_> = evidence
        .iter()
        .filter_map(|item| item["runId"].as_str())
        .collect();
    assert_eq!(evidence_runs.len(), 2, "{evidence:?}");
    for item in evidence {
        let source_text = item["sourceText"]
            .as_str()
            .expect("immutable source snapshot");
        let quote = item["quote"].as_str().expect("quote");
        assert!(
            source_text.contains(quote),
            "quote must be exact source text: {item}"
        );
        assert_eq!(item["sourceHash"], hash(source_text), "{item}");
        assert!(
            !source_text.contains(SECRET),
            "source snapshot must redact configured credentials: {item}"
        );
        assert_eq!(item["conversationId"], conversation);
        assert_eq!(item["epochId"], "learning-epoch");
        assert_eq!(
            item["traceId"],
            format!("trace-{}", item["runId"].as_str().unwrap())
        );
        assert!(item["sourceId"]
            .as_str()
            .unwrap()
            .starts_with("run:learning-"));
    }
    let singleton = findings
        .iter()
        .find(|finding| finding["title"] == "Singleton needs guidance")
        .expect("singleton finding");
    assert_eq!(singleton["occurrences"], 1);
    assert_eq!(singleton["eligible"], false);
    assert!(
        findings.iter().all(|finding| !finding["title"]
            .as_str()
            .unwrap_or_default()
            .contains("Invented quotation")
            && !finding["title"]
                .as_str()
                .unwrap_or_default()
                .contains("Unknown source")),
        "unsupported findings must not be returned: {findings:?}"
    );

    let request = {
        let captured = mock.requests.lock().unwrap();
        assert_eq!(
            captured.len(),
            1,
            "POST should perform one bounded analysis request"
        );
        captured[0].clone()
    };
    let request_text = request.to_string();
    assert!(
        !request_text.contains(PRIVATE_MARKER),
        "foreign project source leaked to model"
    );
    assert!(
        !request_text.contains(SECRET),
        "operator secret leaked to model"
    );
    assert!(
        !request_text.contains("learning-provider-test-key"),
        "provider key leaked to model"
    );
    assert!(
        request["tools"].as_array().is_none_or(Vec::is_empty),
        "review model must not receive tools: {}",
        request
    );

    assert_eq!(
        std::fs::read(home.path().join("config.toml")).unwrap(),
        config_before
    );
    assert_eq!(
        std::fs::read(home.path().join("credentials.toml")).unwrap(),
        credentials_before
    );
    assert_eq!(
        std::fs::read(home.path().join("agents/software-engineer.md")).unwrap(),
        agent_before
    );

    let (issues_before, issue_occurrences_before): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),COALESCE(SUM(occurrences),0) FROM issues WHERE project_id=?1",
    )
    .bind(&project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        issues_before >= 1,
        "eligible learning findings should be deduplicated in Issues"
    );
    let (rescan_status, rescanned) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(rescan_status, StatusCode::CREATED, "{rescanned}");
    assert_eq!(
        rescanned["id"], review["id"],
        "unchanged corpus reuses the same report"
    );
    assert_eq!(rescanned["findings"], review["findings"]);
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        1,
        "unchanged corpus should not call the provider twice"
    );
    let (issues_after, issue_occurrences_after): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),COALESCE(SUM(occurrences),0) FROM issues WHERE project_id=?1",
    )
    .bind(&project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (issues_after, issue_occurrences_after),
        (issues_before, issue_occurrences_before),
        "an unchanged rescan must not inflate durable Issue occurrences"
    );

    let ledger: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT origin,project_id FROM spend_ledger WHERE origin='learning_review'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!ledger.is_empty(), "review inference is metered");
    assert!(
        ledger
            .iter()
            .all(|(origin, project_id)| origin == "learning_review"
                && project_id.as_deref() == Some(&project)),
        "LearningReview spend must remain scoped to its project: {ledger:?}"
    );

    let listed = api.get(&endpoint).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{listed}");
    assert!(listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == review["id"]));
    sqlx::query("DELETE FROM runtime_runs WHERE conversation_id=?1")
        .bind(&conversation)
        .execute(&pool)
        .await
        .expect("delete source runs after snapshots are stored");
    sqlx::query("DELETE FROM trace_spans WHERE conversation_id=?1")
        .bind(&conversation)
        .execute(&pool)
        .await
        .expect("delete source traces after snapshots are stored");
    let (reopened_api, _) = setup(home.path(), Mock::valid()).await;
    let after_reopen = reopened_api.get(&endpoint).await;
    let persisted = after_reopen["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == review["id"])
        .expect("saved report after source deletion and app/database reopen");
    assert_eq!(
        persisted, &review,
        "review DTO and evidence snapshots are durable"
    );
    write_artifact(
        "project_learning.json",
        &json!({"review": review, "listed": after_reopen}),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn empty_projects_skip_inference_and_real_completed_chat_enters_the_corpus() {
    let mock = Mock::valid();
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let (project, conversation) = project_conversation(&api, &pool, "Empty Learning Project").await;
    let endpoint = format!("/api/projects/{project}/learning-reviews");
    assert!(api.get(&endpoint).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    let (status, review) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["analyzedEpisodes"], 0);
    assert!(review["findings"].as_array().unwrap().is_empty());

    for method in [Method::GET, Method::POST] {
        let result = api
            .call(
                method.clone(),
                "/api/projects/learning-project-missing/learning-reviews",
                (method == Method::POST).then_some(json!({})),
            )
            .await;
        assert_eq!(result.0, StatusCode::NOT_FOUND, "{method}: {}", result.1);
    }
    assert!(
        mock.requests.lock().unwrap().is_empty(),
        "empty/unknown Projects never trigger inference"
    );
    let foreign_project = api
        .post("/api/projects", json!({"name":"Foreign Main Project"}))
        .await;
    let foreign_project = foreign_project["id"].as_str().unwrap().to_owned();
    let (status, run) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "message": "Reply with a short release summary.",
                "conversationId": "desktop",
                "projectId": project
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let id = run["id"].as_str().unwrap().to_owned();
    let completed = api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM runtime_run_projects rp \
                 JOIN runtime_runs r ON r.id=rp.run_id \
                 JOIN project_requests pr ON pr.run_id=r.id \
                 JOIN project_result_messages delivered ON delivered.run_id=r.id \
                 JOIN trace_spans t ON t.trace_id=r.trace_id \
                 WHERE r.id=? AND rp.project_id=? AND rp.origin_conversation_id='desktop' \
                   AND t.parent_span_id IS NULL AND t.kind='request' AND t.name='Project Main' \
                   AND t.status='ok' AND t.project_id=rp.project_id AND t.agent_id=rp.agent_id \
                   AND t.conversation_id=rp.origin_conversation_id AND t.epoch_id IS NOT NULL",
            )
            .bind(&id)
            .bind(&project)
            .fetch_one(&pool)
            .await
            .unwrap();
            if count > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect(
        "completed Project Main request, Main synthesis delivery, and correctly attributed root trace flush",
    );
    let (coordinator_agent,): (String,) =
        sqlx::query_as("SELECT agent_id FROM runtime_run_projects WHERE run_id=?")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(coordinator_agent, "main");
    *mock.content.lock().unwrap() = json!({"findings":[{
        "category":"non_compliance",
        "title":"Project Main output appears in the review corpus",
        "explanation":"A completed Project Main trace provides scoped evidence.",
        "suggestion":"Review Project Main output before closing the request.",
        "evidence":[{"sourceId":format!("run:{id}:output"),"quote":"Repeatedly skip the required release review"}]
    }]}).to_string();
    let (status, actual) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{actual}");
    assert_eq!(
        actual["analyzedEpisodes"], 1,
        "a completed Project Main run must enter its Project corpus: {actual}"
    );
    let main_finding = actual["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["title"] == "Project Main output appears in the review corpus")
        .expect("supported Main output finding");
    let main_evidence = &main_finding["evidence"][0];
    assert_eq!(main_evidence["runId"], id);
    assert_eq!(main_evidence["conversationId"], "desktop");
    assert_eq!(main_evidence["projectId"], project);
    assert_eq!(main_evidence["agentId"], coordinator_agent);

    let (status, system_report) = api
        .call(Method::POST, "/api/learning-reviews", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{system_report}");
    assert_eq!(system_report["analyzedEpisodes"], 1, "{system_report}");
    let system_main_finding = system_report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["title"] == "Project Main output appears in the review corpus")
        .expect("system review includes matching Main evidence");
    let system_main_evidence = &system_main_finding["evidence"][0];
    assert_eq!(system_main_evidence["conversationId"], "desktop");
    assert_eq!(system_main_evidence["projectId"], project);
    assert_eq!(system_main_evidence["agentId"], coordinator_agent);
    let inference_requests_before_forged_scope_checks = mock.requests.lock().unwrap().len();

    sqlx::query("UPDATE trace_spans SET project_id=? WHERE trace_id=(SELECT trace_id FROM runtime_runs WHERE id=?) AND parent_span_id IS NULL")
        .bind(&foreign_project)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    for route in [endpoint.as_str(), "/api/learning-reviews"] {
        let (status, report) = api.call(Method::POST, route, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{route}: {report}");
        assert_eq!(
            report["analyzedEpisodes"], 0,
            "forged root project: {report}"
        );
    }
    sqlx::query("UPDATE trace_spans SET project_id=?,agent_id='forged-main' WHERE trace_id=(SELECT trace_id FROM runtime_runs WHERE id=?) AND parent_span_id IS NULL")
        .bind(&project)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    for route in [endpoint.as_str(), "/api/learning-reviews"] {
        let (status, report) = api.call(Method::POST, route, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{route}: {report}");
        assert_eq!(report["analyzedEpisodes"], 0, "forged root agent: {report}");
    }
    sqlx::query("UPDATE trace_spans SET agent_id=?,conversation_id=? WHERE trace_id=(SELECT trace_id FROM runtime_runs WHERE id=?) AND parent_span_id IS NULL")
        .bind(&coordinator_agent)
        .bind(&conversation)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    for route in [endpoint.as_str(), "/api/learning-reviews"] {
        let (status, report) = api.call(Method::POST, route, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{route}: {report}");
        assert_eq!(
            report["analyzedEpisodes"], 0,
            "forged root origin: {report}"
        );
    }
    sqlx::query("UPDATE trace_spans SET conversation_id='desktop' WHERE trace_id=(SELECT trace_id FROM runtime_runs WHERE id=?) AND parent_span_id IS NULL")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_run_projects SET project_id=? WHERE run_id=?")
        .bind(&foreign_project)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    for route in [endpoint.as_str(), "/api/learning-reviews"] {
        let (status, report) = api.call(Method::POST, route, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{route}: {report}");
        assert_eq!(
            report["analyzedEpisodes"], 0,
            "foreign Main binding: {report}"
        );
    }
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        inference_requests_before_forged_scope_checks,
        "forged Main attribution never reaches either review model"
    );
    write_artifact(
        "project_learning_runtime.json",
        &json!({"run": completed, "review": actual, "systemReview": system_report}),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_model_output_is_not_saved_as_a_clean_review() {
    let mock = Mock::new("not a JSON object".to_owned());
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let (project, conversation) =
        project_conversation(&api, &pool, "Malformed Learning Project").await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "malformed-a",
        "release",
        OUTPUT_A,
    )
    .await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "malformed-b",
        "release",
        OUTPUT_B,
    )
    .await;
    let endpoint = format!("/api/projects/{project}/learning-reviews");
    let (status, body) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert!(
        !status.is_success(),
        "malformed model response must fail: {body}"
    );
    assert!(api.get(&endpoint).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_cap_and_kill_switch_block_learning_inference() {
    let mock = Mock::valid();
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let capped = api
        .post(
            "/api/projects",
            json!({"name": "Capped Learning Project", "dailyUsdCap": 0}),
        )
        .await;
    let capped_id = capped["id"].as_str().unwrap().to_owned();
    let capped_conversation =
        seed_project_conversation(&pool, &capped_id, "Capped Learning Project").await;
    seed_run(
        &pool,
        &capped_id,
        &capped_conversation,
        "capped-a",
        "release",
        OUTPUT_A,
    )
    .await;
    seed_run(
        &pool,
        &capped_id,
        &capped_conversation,
        "capped-b",
        "release",
        OUTPUT_B,
    )
    .await;
    let capped_endpoint = format!("/api/projects/{capped_id}/learning-reviews");
    let (cap_status, cap_body) = api
        .call(Method::POST, &capped_endpoint, Some(json!({})))
        .await;
    assert_eq!(
        cap_status,
        StatusCode::TOO_MANY_REQUESTS,
        "Project daily cap should block a paid review: {cap_body}"
    );
    assert!(api.get(&capped_endpoint).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(
        mock.requests.lock().unwrap().is_empty(),
        "cap rejection precedes provider call"
    );

    let (project, conversation) =
        project_conversation(&api, &pool, "Kill Switch Learning Project").await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "killed-a",
        "release",
        OUTPUT_A,
    )
    .await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "killed-b",
        "release",
        OUTPUT_B,
    )
    .await;
    api.post("/api/system/kill-switch", json!({"engaged": true}))
        .await;
    let endpoint = format!("/api/projects/{project}/learning-reviews");
    let (kill_status, kill_body) = api.call(Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(
        kill_status,
        StatusCode::LOCKED,
        "kill switch should block a review: {kill_body}"
    );
    assert!(api.get(&endpoint).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(
        mock.requests.lock().unwrap().is_empty(),
        "kill switch rejection precedes provider call"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_project_reviews_return_conflict() {
    let mock = Mock::gated();
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let (project, conversation) =
        project_conversation(&api, &pool, "Concurrent Learning Project").await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "concurrent-a",
        "release",
        OUTPUT_A,
    )
    .await;
    seed_run(
        &pool,
        &project,
        &conversation,
        "concurrent-b",
        "release",
        OUTPUT_B,
    )
    .await;
    let endpoint = format!("/api/projects/{project}/learning-reviews");
    let api = Arc::new(api);
    let first_api = api.clone();
    let first_endpoint = endpoint.clone();
    let first = tokio::spawn(async move {
        first_api
            .call(Method::POST, &first_endpoint, Some(json!({})))
            .await
    });
    let entered = mock.entered.as_ref().unwrap().clone();
    let release = mock.release.as_ref().unwrap().clone();
    tokio::time::timeout(std::time::Duration::from_secs(5), entered.notified())
        .await
        .expect("first request reaches controlled provider barrier");
    let second_api = api.clone();
    let mut second = tokio::spawn(async move {
        second_api
            .call(Method::POST, &endpoint, Some(json!({})))
            .await
    });
    let second_result = tokio::time::timeout(std::time::Duration::from_secs(5), &mut second).await;
    release.notify_waiters();
    let first = first.await.expect("first request task");
    let second = match second_result {
        Ok(joined) => joined.expect("second request task"),
        Err(_) => second
            .await
            .expect("second request settles after releasing provider"),
    };
    assert_eq!(first.0, StatusCode::CREATED, "{}", first.1);
    assert_eq!(second.0, StatusCode::CONFLICT, "{}", second.1);
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        1,
        "only the admitted request reaches inference"
    );
}
