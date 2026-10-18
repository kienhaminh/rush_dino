//! Silence counts as acceptance only for output the user saw; a correcting follow-up becomes a
//! correction instead (ADR 0035, #313).
//!
//! The server runs as a child process with `TYPESAFE_ENDPOINT` pointed at a mock Jev, which
//! rates a follow-up as a correction when it contains `CORRECTION_MARKER`.
//!
//! Failure scenarios this E2E guards:
//! - a reply the client never displayed is recorded as silently accepted;
//! - a displayed reply followed by a neutral message is not recorded as accepted;
//! - a correcting follow-up is recorded as acceptance, is not a `user` correction, or keeps
//!   quoted third-party text as the user's words;
//! - a reply already rated 👎 is also recorded as accepted;
//! - reporting a reply displayed twice stores it twice, or a user message can be marked seen;
//! - resending the previous message after its reply (Ask again) is not a retry, or also counts
//!   as acceptance;
//! - Jev is never asked, so the acceptance path passes vacuously;
//! - a follow-up sent while a Project runs is judged against its acknowledgment.
//!
//! Writes `$CARGO_TARGET_TMPDIR/silent_acceptance.json`.
use std::sync::{Arc, Mutex};

use axum::{extract::State, routing::post, Json, Router};
use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    server::{open_db, start_server_with_env, wait_until, write_artifact, ServerProcess},
    signed::{OwnedServer, Signed},
    tool_llm::{serve_llm, Llm, ToolHarness},
};

const SECRET: &str = "silent-acceptance-secret";
const JEV_KEY: &str = "silent-acceptance-key";

type Seen = Arc<Mutex<Vec<Value>>>;

/// Correction questions Jev was asked.
fn correction_questions(seen: &Seen) -> Vec<Value> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|request| request["questions"]["correction"].is_object())
        .cloned()
        .collect()
}

async fn jev(State(seen): State<Seen>, Json(request): Json<Value>) -> Json<Value> {
    seen.lock().unwrap().push(request.clone());
    let answers = if request["questions"]["correction"].is_object() {
        let follow_up = request["state"]["follow_up"].as_str().unwrap_or_default();
        let chance = if follow_up.contains("CORRECTION_MARKER") {
            0.92
        } else {
            0.04
        };
        json!({"correction": {"type": "noul", "noul": chance}})
    } else {
        json!({})
    };
    Json(json!({"model": "jev-latest", "answers": answers,
        "usage": {"input_tokens": 10, "output_tokens": 1}}))
}

async fn last_assistant(api: &Signed) -> String {
    let history = api.get("/api/conversations/desktop").await;
    history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "assistant")
        .and_then(|message| message["id"].as_str())
        .expect("assistant reply")
        .to_owned()
}

/// Sends `text` and waits until Jev has judged it against the prior reply.
async fn follow_up(api: &Signed, seen: &Seen, text: &str) {
    let asked = correction_questions(seen).len();
    api.turn("desktop", text).await;
    wait_until("Jev judges the follow-up", || async {
        (correction_questions(seen).len() > asked).then_some(())
    })
    .await;
}

async fn feedback_rows(pool: &sqlx::SqlitePool) -> Vec<(String, String, Option<String>, String)> {
    sqlx::query_as(
        "SELECT provenance, kind, signal, evidence_json FROM observations \
         WHERE kind IN ('feedback','correction') ORDER BY sequence",
    )
    .fetch_all(pool)
    .await
    .expect("feedback rows")
}

struct Env {
    server: ServerProcess,
    pool: sqlx::SqlitePool,
    seen: Seen,
    llm: Llm,
    _jev: OwnedServer,
    _llm: OwnedServer,
}

/// Starts the server on `home` with the recorded LLM and, when `with_jev`, a mock Jev.
async fn start(home: &std::path::Path, with_jev: bool) -> Env {
    let (llm, llm_server) = serve_llm().await;
    let seen = Seen::default();
    let jev_server = OwnedServer::start(
        Router::new()
            .route("/jev", post(jev))
            .with_state(seen.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "recorded".to_owned(),
        base_url: Some(llm_server.base.clone()),
    }];
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = false;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port();
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: with_jev.then(|| JEV_KEY.to_owned()),
        ..Default::default()
    }
    .save_to_path(&home.join("credentials.toml"))
    .expect("save credentials");
    let endpoint = format!("{}/jev", jev_server.base);
    let server =
        start_server_with_env(home, port, SECRET, &[("TYPESAFE_ENDPOINT", &endpoint)]).await;
    let pool = open_db(home).await;
    Env {
        server,
        pool,
        seen,
        llm,
        _jev: jev_server,
        _llm: llm_server,
    }
}

#[tokio::test]
async fn silence_counts_only_for_seen_output() {
    let home = tempfile::tempdir().expect("temp home");
    let env = start(home.path(), true).await;
    let (api, pool, seen) = (&env.server.api, &env.pool, &env.seen);
    let seen_path = |message: &str| format!("/api/conversations/desktop/messages/{message}/seen");

    // Never displayed: a neutral follow-up records nothing.
    api.turn("desktop", "What is the plan?").await;
    let unseen = last_assistant(api).await;
    follow_up(api, seen, "Thanks, next step please.").await;

    // Displayed (reported twice), then a neutral follow-up: silent acceptance.
    let accepted = last_assistant(api).await;
    api.post(&seen_path(&accepted), json!({})).await;
    api.post(&seen_path(&accepted), json!({})).await;
    follow_up(api, seen, "Sounds good, keep going.").await;
    observation(pool, &format!("silent_acceptance:{accepted}")).await;

    // Displayed, then corrected: a user correction, not acceptance.
    let corrected = last_assistant(api).await;
    api.post(&seen_path(&corrected), json!({})).await;
    follow_up(
        api,
        seen,
        "CORRECTION_MARKER no, use tabs here.\n> spaces are fine, says Bob",
    )
    .await;
    observation(pool, "correction:").await;

    // Displayed and rated 👎: the explicit rating wins over silence.
    let rated = last_assistant(api).await;
    api.post(&seen_path(&rated), json!({})).await;
    api.post(
        &format!("/api/conversations/desktop/messages/{rated}/feedback"),
        json!({"rating": "down"}),
    )
    .await;
    follow_up(api, seen, "Moving on to the next item.").await;

    // Displayed, then the same message sent again: a retry of that reply, not acceptance.
    let retried = last_assistant(api).await;
    api.post(&seen_path(&retried), json!({})).await;
    // The server limits WebSocket connects per second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    api.turn("desktop", "Moving on to the next item.").await;
    observation(pool, "retry:").await;

    // A last seen reply accepted in silence: its row, written after every earlier follow-up
    // was judged, closes the window in which a wrong late row could still arrive.
    let closing = last_assistant(api).await;
    api.post(&seen_path(&closing), json!({})).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    follow_up(api, seen, "All clear, thanks.").await;
    observation(pool, &format!("silent_acceptance:{closing}")).await;

    let user_message: String = sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id='desktop' AND role='user' LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let (status, _) = api
        .call(Method::POST, &seen_path(&user_message), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let rows = feedback_rows(pool).await;
    let evidence: Vec<Value> = rows
        .iter()
        .map(|row| serde_json::from_str(&row.3).unwrap())
        .collect();
    let summary: Vec<(&str, &str, Option<&str>, &str)> = rows
        .iter()
        .zip(&evidence)
        .map(|(row, evidence)| {
            (
                row.0.as_str(),
                row.1.as_str(),
                row.2.as_deref(),
                evidence["messageId"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "system",
                "feedback",
                Some("silent_acceptance"),
                accepted.as_str()
            ),
            ("user", "correction", None, corrected.as_str()),
            ("user", "feedback", Some("thumbs_down"), rated.as_str()),
            ("system", "feedback", Some("retry"), retried.as_str()),
            (
                "system",
                "feedback",
                Some("silent_acceptance"),
                closing.as_str()
            ),
        ],
        "{rows:?}"
    );
    assert_ne!(unseen, accepted);
    assert_eq!(
        evidence[1]["thirdPartyQuotes"],
        json!(["spaces are fine, says Bob"])
    );
    let correction: String =
        sqlx::query_scalar("SELECT content FROM observations WHERE kind='correction'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(correction.contains("use tabs here"), "{correction}");
    assert!(!correction.contains("Bob"), "{correction}");
    assert!(evidence[1]["userMessageId"].is_string(), "{evidence:?}");
    let seen_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT message_id, channel FROM output_seen ORDER BY seen_at")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(seen_rows.len(), 5, "{seen_rows:?}");
    assert!(seen_rows.iter().all(|row| row.1 == "desktop"));
    assert_eq!(correction_questions(seen).len(), 5);

    write_artifact(
        "silent_acceptance.json",
        &json!({"observations": rows.iter().zip(&evidence).map(|(row, evidence)| json!({
            "provenance": row.0, "kind": row.1, "signal": row.2, "evidence": evidence,
        })).collect::<Vec<_>>(), "seen": seen_rows, "jevQuestions": correction_questions(seen).len()}),
    );
}

/// Sends `text` to `project` from Main, waits for the Project run and its result in `desktop`,
/// and returns that result's message id.
async fn project_turn(api: &Signed, pool: &sqlx::SqlitePool, project: &str, text: &str) -> String {
    let ack = api
        .turn_with("desktop", text, json!({"project_id": project}))
        .await;
    let run = ack["run_id"].as_str().expect("Project run id").to_owned();
    let done = api
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let result = format!("project-result-{run}");
    wait_until("the Project result in Main", || async {
        let found: Option<String> = sqlx::query_scalar("SELECT id FROM messages WHERE id=?")
            .bind(&result)
            .fetch_optional(pool)
            .await
            .unwrap();
        found
    })
    .await
}

type Signal = (
    Option<String>,
    String,
    String,
    Option<String>,
    String,
    String,
);

/// Waits for the newest Observation whose `source_id` starts with `source_prefix`; returns its
/// scope, provenance, kind, signal, evaluated message and the user message carrying it.
async fn observation(pool: &sqlx::SqlitePool, source_prefix: &str) -> Signal {
    wait_until(source_prefix, || async {
        let row: Option<Signal> = sqlx::query_as(
            "SELECT project_id, provenance, kind, signal, \
                   json_extract(evidence_json, '$.messageId'), \
                   json_extract(evidence_json, '$.userMessageId') FROM observations \
                 WHERE source_id LIKE ?1 || '%' ORDER BY sequence DESC LIMIT 1",
        )
        .bind(source_prefix)
        .fetch_optional(pool)
        .await
        .unwrap();
        row
    })
    .await
}

#[tokio::test]
async fn project_retries_and_corrections_are_scored_in_their_project() {
    let home = tempfile::tempdir().expect("temp home");
    let env = start(home.path(), true).await;
    let (api, pool) = (&env.server.api, &env.pool);
    let project = api.post("/api/projects", json!({"name": "alpha"})).await;
    let project_id = project["id"].as_str().unwrap().to_owned();

    // Ask again on a Project result: a retry of that result, in its Project.
    let first = project_turn(api, pool, &project_id, "Plan the alpha release.").await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let second = project_turn(api, pool, &project_id, "Plan the alpha release.").await;
    let user_message = |result: &str| result.replacen("project-result-", "project-user-", 1);
    let retry = observation(pool, "retry:").await;
    assert_eq!(
        retry,
        (
            Some(project_id.clone()),
            "system".to_owned(),
            "feedback".to_owned(),
            Some("retry".to_owned()),
            first.clone(),
            user_message(&second),
        )
    );

    // A correcting follow-up to a Project result: the user's correction, in its Project.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let third = project_turn(
        api,
        pool,
        &project_id,
        "CORRECTION_MARKER no, alpha ships on Fridays.",
    )
    .await;
    let correction = observation(pool, "correction:").await;
    assert_eq!(
        correction,
        (
            Some(project_id.clone()),
            "user".to_owned(),
            "correction".to_owned(),
            None,
            second.clone(),
            user_message(&third),
        )
    );

    write_artifact(
        "project_follow_ups.json",
        &json!({"projectId": project_id, "retry": format!("{retry:?}"),
            "correction": format!("{correction:?}")}),
    );
}

#[tokio::test]
async fn a_project_dispatch_by_main_is_not_the_users_follow_up() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, _) = h.create_project("beta").await;
    let run = |message: String| {
        let api = &h.api;
        async move {
            let (status, run) = api
                .call(
                    Method::POST,
                    "/api/runs",
                    Some(json!({"message": message, "conversationId": "desktop"})),
                )
                .await;
            assert!(status.is_success(), "{run}");
            let id = run["id"].as_str().unwrap().to_owned();
            let done = api
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
                ))
                .await;
            assert_eq!(done["state"], "completed", "{done}");
            done
        }
    };
    run("Plan the beta.".to_owned()).await;
    // Main hands the same words to the Project as its own task, not as a user message.
    let dispatch = json!({"steps": [[{"tool": "project", "args": {
        "action": "dispatch", "project_id": project_id, "task": "Plan the beta.",
    }}]]});
    run(dispatch.to_string()).await;
    let project_run: String = wait_until("the dispatched Project run", || async {
        sqlx::query_scalar("SELECT run_id FROM runtime_run_projects WHERE project_id=?")
            .bind(&project_id)
            .fetch_optional(h.state.pool().as_ref())
            .await
            .unwrap()
    })
    .await;
    let done = h
        .api
        .get(&format!(
            "/api/runs/{project_run}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let signals: Vec<String> = sqlx::query_scalar("SELECT source_id FROM observations")
        .fetch_all(h.state.pool().as_ref())
        .await
        .unwrap();
    assert!(signals.is_empty(), "{signals:?}");
    write_artifact(
        "project_dispatch_follow_up.json",
        &json!({"projectId": project_id, "projectRun": project_run, "observations": signals}),
    );
    h.stop().await;
}

#[tokio::test]
async fn without_jev_only_retries_are_recorded() {
    let home = tempfile::tempdir().expect("temp home");
    let env = start(home.path(), false).await;
    let (api, pool) = (&env.server.api, &env.pool);
    let seen_path = |message: &str| format!("/api/conversations/desktop/messages/{message}/seen");
    let pause = || tokio::time::sleep(std::time::Duration::from_millis(1100));

    api.turn("desktop", "What is the plan?").await;
    let neutral = last_assistant(api).await;
    api.post(&seen_path(&neutral), json!({})).await;
    pause().await;
    // Seen, then a neutral follow-up: no acceptance is guessed without Jev.
    api.turn("desktop", "Sounds good, keep going.").await;
    let corrected = last_assistant(api).await;
    api.post(&seen_path(&corrected), json!({})).await;
    pause().await;
    // Seen, then a correcting follow-up: nothing judges it a correction.
    api.turn("desktop", "CORRECTION_MARKER no, use tabs here.")
        .await;
    let retried = last_assistant(api).await;
    pause().await;
    api.turn("desktop", "CORRECTION_MARKER no, use tabs here.")
        .await;
    observation(pool, "retry:").await;

    let rows = feedback_rows(pool).await;
    let signals: Vec<(&str, Option<&str>, String)> = rows
        .iter()
        .map(|row| {
            let evidence: Value = serde_json::from_str(&row.3).unwrap();
            (
                row.1.as_str(),
                row.2.as_deref(),
                evidence["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        signals,
        [("feedback", Some("retry"), retried.clone())],
        "{rows:?}"
    );
    assert!(env.seen.lock().unwrap().is_empty(), "Jev was called");

    write_artifact(
        "follow_ups_without_jev.json",
        &json!({"signals": format!("{signals:?}")}),
    );
}

#[tokio::test]
async fn a_follow_up_before_the_project_result_is_not_judged_against_its_acknowledgment() {
    let home = tempfile::tempdir().expect("temp home");
    let env = start(home.path(), true).await;
    let (api, pool, seen) = (&env.server.api, &env.pool, &env.seen);
    let seen_path = |message: &str| format!("/api/conversations/desktop/messages/{message}/seen");
    let project = api.post("/api/projects", json!({"name": "gamma"})).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let paused = env.llm.pause_request_containing("PAUSE_PROJECT_MARKER");
    let ack = api
        .turn_with(
            "desktop",
            "PAUSE_PROJECT_MARKER Plan the gamma launch.",
            json!({"project_id": project_id}),
        )
        .await;
    let run = ack["run_id"].as_str().expect("Project run id").to_owned();
    let acknowledgment = format!("project-ack-{run}");
    paused.wait_for_request().await;
    // The client displays the acknowledgment, then the user writes before the result.
    api.post(&seen_path(&acknowledgment), json!({})).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    api.turn(
        "desktop",
        "CORRECTION_MARKER no, plan the beta launch first.",
    )
    .await;
    paused.release();
    let done = api
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let result = format!("project-result-{run}");
    wait_until("the Project result in Main", || async {
        let found: Option<String> = sqlx::query_scalar("SELECT id FROM messages WHERE id=?")
            .bind(&result)
            .fetch_optional(pool)
            .await
            .unwrap();
        found
    })
    .await;

    // The result is the reply the next message follows up.
    api.post(&seen_path(&result), json!({})).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    follow_up(api, seen, "All clear, thanks.").await;
    observation(pool, &format!("silent_acceptance:{result}")).await;

    let rows = feedback_rows(pool).await;
    let summary: Vec<(Option<String>, String)> = rows
        .iter()
        .map(|row| {
            let evidence: Value = serde_json::from_str(&row.3).unwrap();
            (
                row.2.clone(),
                evidence["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [(Some("silent_acceptance".to_owned()), result.clone())],
        "{rows:?}"
    );
    assert_eq!(correction_questions(seen).len(), 1);
    write_artifact(
        "project_follow_up_before_result.json",
        &json!({"projectId": project_id, "acknowledgment": acknowledgment, "result": result,
            "observations": summary.iter().map(|(signal, message)| json!({
                "signal": signal, "messageId": message,
            })).collect::<Vec<_>>()}),
    );
}
