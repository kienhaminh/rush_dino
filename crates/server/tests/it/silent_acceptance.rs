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
//! - Jev is never asked, so the acceptance path passes vacuously.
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
    server::{open_db, start_server_with_env, wait_until, write_artifact},
    signed::{OwnedServer, Signed},
    tool_llm::serve_llm,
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

#[tokio::test]
async fn silence_counts_only_for_seen_output() {
    let home = tempfile::tempdir().expect("temp home");
    let (_llm, llm_server) = serve_llm().await;
    let seen = Seen::default();
    let jev_server = OwnedServer::start(
        Router::new()
            .route("/jev", post(jev))
            .with_state(seen.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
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
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: Some(JEV_KEY.to_owned()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .expect("save credentials");
    let endpoint = format!("{}/jev", jev_server.base);
    let server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("TYPESAFE_ENDPOINT", &endpoint)],
    )
    .await;
    let api = &server.api;
    let pool = open_db(home.path()).await;
    let seen_path = |message: &str| format!("/api/conversations/desktop/messages/{message}/seen");

    // Never displayed: a neutral follow-up records nothing.
    api.turn("desktop", "What is the plan?").await;
    let unseen = last_assistant(api).await;
    follow_up(api, &seen, "Thanks, next step please.").await;

    // Displayed (reported twice), then a neutral follow-up: silent acceptance.
    let accepted = last_assistant(api).await;
    api.post(&seen_path(&accepted), json!({})).await;
    api.post(&seen_path(&accepted), json!({})).await;
    follow_up(api, &seen, "Sounds good, keep going.").await;

    // Displayed, then corrected: a user correction, not acceptance.
    let corrected = last_assistant(api).await;
    api.post(&seen_path(&corrected), json!({})).await;
    follow_up(
        api,
        &seen,
        "CORRECTION_MARKER no, use tabs here.\n> spaces are fine, says Bob",
    )
    .await;

    // Displayed and rated 👎: the explicit rating wins over silence.
    let rated = last_assistant(api).await;
    api.post(&seen_path(&rated), json!({})).await;
    api.post(
        &format!("/api/conversations/desktop/messages/{rated}/feedback"),
        json!({"rating": "down"}),
    )
    .await;
    follow_up(api, &seen, "Moving on to the next item.").await;

    // Displayed, then the same message sent again: a retry of that reply, not acceptance.
    let retried = last_assistant(api).await;
    api.post(&seen_path(&retried), json!({})).await;
    // The server limits WebSocket connects per second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    api.turn("desktop", "Moving on to the next item.").await;

    let user_message: String = sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id='desktop' AND role='user' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, _) = api
        .call(Method::POST, &seen_path(&user_message), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let rows = wait_until("feedback Observations", || async {
        let rows = feedback_rows(&pool).await;
        (rows.len() >= 4).then_some(rows)
    })
    .await;
    // Let any late follow-up task land before checking nothing else was recorded.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let rows = {
        let late = feedback_rows(&pool).await;
        assert_eq!(late, rows, "a late Observation arrived");
        late
    };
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
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(correction.contains("use tabs here"), "{correction}");
    assert!(!correction.contains("Bob"), "{correction}");
    assert!(evidence[1]["userMessageId"].is_string(), "{evidence:?}");
    let seen_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT message_id, channel FROM output_seen ORDER BY seen_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(seen_rows.len(), 4, "{seen_rows:?}");
    assert!(seen_rows.iter().all(|row| row.1 == "desktop"));
    assert_eq!(correction_questions(&seen).len(), 4);

    write_artifact(
        "silent_acceptance.json",
        &json!({"observations": rows.iter().zip(&evidence).map(|(row, evidence)| json!({
            "provenance": row.0, "kind": row.1, "signal": row.2, "evidence": evidence,
        })).collect::<Vec<_>>(), "seen": seen_rows, "jevQuestions": correction_questions(&seen).len()}),
    );
}
