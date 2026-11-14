//! Real CLI/catalog/HTTP persistence boundaries. Only the unavailable provider and a lost
//! transport response are doubles; Run admission and restart use real owners.
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use rushdino_agent::runtime::AssistantRunParams;
use serde_json::{json, Value};

use crate::support::{
    cli, free_port, head_commit, serve, start_isolated_server, start_server, write_evidence,
    write_home, Evidence, Http,
};

const SECRET: &str = "unified-management-test-secret";

async fn call(home: &Path, ev: &mut Evidence, case: &str, args: &[&str], code: i32) -> Value {
    let out = cli(home, args).await;
    ev.cli(case, args, &out);
    assert_eq!(out.code, code, "{case}: {} {}", out.stdout, out.stderr);
    out.envelope()
}

fn replay(original: &Value, repeated: &Value) {
    assert_eq!(repeated["replayed"], true, "{repeated}");
    for key in [
        "commandId",
        "contractVersion",
        "requestId",
        "status",
        "data",
    ] {
        assert_eq!(original[key], repeated[key], "replay changed {key}");
    }
}

fn save(name: &str, ev: &Evidence) {
    let transcript = ev.transcript();
    for secret in [SECRET, crate::support::PROVIDER_KEY] {
        assert!(
            !transcript.contains(secret),
            "credential leaked into evidence"
        );
    }
    write_evidence(
        name,
        &json!({"commit":head_commit(), "model":"unavailable loopback provider; no paid inference", "events":ev.events.len()}),
        &ev.events,
        "cargo test -p rushdino-cli --test it unified_management:: -- --nocapture\n",
        &[],
    );
}

type LostResponse = (String, Arc<Mutex<Option<Value>>>);

/// Forward the real signed request, then lose only its response at the external transport seam.
async fn lose_response(
    State((upstream, captured)): State<LostResponse>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, &'static str) {
    let response = reqwest::Client::new()
        .post(format!("{upstream}/api/commands/v1/invoke"))
        .headers(headers)
        .body(body)
        .send()
        .await
        .expect("forward request");
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let admission = response.json().await.expect("admission response");
    *captured.lock().unwrap() = Some(admission);
    (StatusCode::BAD_GATEWAY, "upstream response lost")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_run_admission_replays_queued_handle_after_failed_work_and_restart() {
    let provider = serve(
        Router::new().fallback(|| async { (StatusCode::SERVICE_UNAVAILABLE, "offline provider") }),
    )
    .await;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, Some(&provider));
    let mut server = start_isolated_server(home, config.clone()).await;
    let http = Http::new(port, Some(SECRET));
    let captured = Arc::new(Mutex::new(None));
    let proxy = serve(
        Router::new()
            .route("/api/commands/v1/invoke", post(lose_response))
            .with_state((format!("http://127.0.0.1:{port}"), captured.clone())),
    )
    .await;
    let proxy_port = proxy.rsplit(':').next().unwrap().parse().unwrap();
    let client = tempfile::tempdir().unwrap();
    write_home(client.path(), proxy_port, SECRET, None);
    let args = [
        "run",
        "start",
        "--conversation-id",
        "desktop",
        "--message",
        "Offline replay test",
        "--request-id",
        "run-stable",
    ];
    let mut ev = Evidence::default();
    let lost = call(client.path(), &mut ev, "lost-response", &args, 7).await;
    assert_eq!(lost["status"], "unknown", "{lost}");
    assert_eq!(lost["data"], Value::Null);
    assert_eq!(lost["error"]["code"], "transport_unavailable");
    assert_eq!(lost["error"]["recovery"], "inspect_state");
    let original = captured
        .lock()
        .unwrap()
        .clone()
        .expect("durable admission was forwarded");
    ev.record("actual-admission", "proxy-upstream", original.clone());
    let id = original["data"]["run"]["id"].as_str().unwrap();
    assert_eq!(original["status"], "accepted");
    assert_eq!(original["replayed"], false);
    assert_eq!(
        original["data"],
        json!({"run":{"id":id,"state":"queued","outcome":"pending","error":null}})
    );

    // Repair transport only, preserving the client's durable journal and request identity.
    write_home(client.path(), port, SECRET, None);
    let failed = call(
        client.path(),
        &mut ev,
        "wait-provider-failure",
        &[
            "run",
            "wait",
            "--id",
            id,
            "--until",
            "terminal",
            "--timeout-ms",
            "60000",
        ],
        0,
    )
    .await;
    assert_eq!(
        failed["status"], "succeeded",
        "observation succeeds even when work fails"
    );
    assert_eq!(failed["data"]["run"]["state"], "failed");
    assert_eq!(failed["data"]["run"]["outcome"], "failure");
    assert_eq!(
        failed["data"]["run"]["error"],
        "Run execution reported an error."
    );
    replay(
        &original,
        &call(client.path(), &mut ev, "failed-start-replay", &args, 6).await,
    );
    for until in ["actionable", "terminal"] {
        let observed = call(
            client.path(),
            &mut ev,
            "zero-timeout-failed",
            &[
                "run",
                "wait",
                "--id",
                id,
                "--until",
                until,
                "--timeout-ms",
                "0",
            ],
            0,
        )
        .await;
        assert_eq!(observed["status"], "succeeded");
        assert_eq!(observed["data"], failed["data"]);
    }
    let get = call(
        client.path(),
        &mut ev,
        "get-failed",
        &["run", "get", "--id", id],
        0,
    )
    .await;
    assert_eq!(get["data"], failed["data"]);
    let (status, detail) = http.get(&format!("/api/runs/{id}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["snapshot"]["conversationId"], "desktop");
    server.stop().await;
    server = start_isolated_server(home, config).await;
    replay(
        &original,
        &call(client.path(), &mut ev, "start-restart-replay", &args, 6).await,
    );
    let (status, runs) = http.get("/api/runs").await;
    assert_eq!(status, 200, "{runs}");
    let items = runs["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        1,
        "reconciliation started duplicate work: {runs}"
    );
    assert_eq!(items[0]["id"], id);
    ev.record("single-durable-run", "http", runs);
    server.stop().await;
    save("unified_management_run_replay", &ev);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn zero_timeout_observes_pending_and_actionable_without_aborting_work() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home, config).await;
    let runtime = rushdino_agent::AgentRuntime::new(server.state.pool());
    // Public admission API creates a queued Run without an executing provider future or race.
    runtime
        .insert_assistant_run(
            "observable",
            AssistantRunParams {
                session_id: "observation-fixture",
                conversation_id: "desktop",
                title: "Observation fixture",
                input_text: "No inference",
                provider: "offline",
                model: "offline",
                fallback_profile_id: None,
                origin: Default::default(),
                parent_session_id: None,
                parent_run_id: None,
                selected_skills: &[],
            },
        )
        .await
        .unwrap();
    let mut ev = Evidence::default();
    let get = call(
        home,
        &mut ev,
        "get-queued",
        &["run", "get", "--id", "observable"],
        0,
    )
    .await;
    assert_eq!(get["status"], "succeeded");
    assert_eq!(get["data"]["run"]["state"], "queued");
    for until in ["actionable", "terminal"] {
        let waiting = call(
            home,
            &mut ev,
            "deadline-queued",
            &[
                "run",
                "wait",
                "--id",
                "observable",
                "--until",
                until,
                "--timeout-ms",
                "0",
            ],
            6,
        )
        .await;
        assert_eq!(waiting["status"], "accepted");
        assert_eq!(waiting["data"], get["data"]);
    }
    runtime
        .mark_awaiting_input("observable", "ask_user")
        .await
        .unwrap();
    let actionable = call(
        home,
        &mut ev,
        "actionable-input",
        &[
            "run",
            "wait",
            "--id",
            "observable",
            "--until",
            "actionable",
            "--timeout-ms",
            "0",
        ],
        0,
    )
    .await;
    assert_eq!(actionable["status"], "succeeded");
    assert_eq!(actionable["data"]["run"]["state"], "awaiting_input");
    assert_eq!(actionable["data"]["run"]["outcome"], "pending");
    let terminal = call(
        home,
        &mut ev,
        "terminal-still-pending",
        &[
            "run",
            "wait",
            "--id",
            "observable",
            "--until",
            "terminal",
            "--timeout-ms",
            "0",
        ],
        6,
    )
    .await;
    assert_eq!(terminal["status"], "accepted");
    assert_eq!(terminal["data"], actionable["data"]);
    let default = call(
        home,
        &mut ev,
        "default-is-actionable",
        &["run", "wait", "--id", "observable", "--timeout-ms", "0"],
        0,
    )
    .await;
    assert_eq!(default["data"], actionable["data"]);
    assert_eq!(
        runtime.get_run("observable").await.unwrap().state,
        rushdino_agent::RunState::AwaitingInput
    );
    server.stop().await;
    save("unified_management_run_observation", &ev);
}
