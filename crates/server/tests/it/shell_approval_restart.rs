//! Durable approvals resume the same turn without repeating completed shell effects.
use crate::support::{
    server::{start_server_without_shell_fence, wait_until, write_artifact},
    tool_llm::{serve_llm, strip_sent_header},
};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

#[tokio::test]
async fn approval_survives_restart_and_completed_siblings_do_not_repeat() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let (llm, llm_server) = serve_llm().await;
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "recorded".into(),
        name: "recorded".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.agent.acknowledge_tool_work = false;
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "recorded".into(),
        model: "gpt-6.1-terra".into(),
    });
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "approval-restart-test";
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let effect = home.path().join("effects.txt");
    let mut server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let message = json!({"calls":[
        {"tool":"bash", "args":{"command":format!("echo first >> {}", effect.display())}},
        {"tool":"bash", "args":{"command":format!("echo second >> {}", effect.display())}}
    ]})
    .to_string();
    let (status, run) = server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"conversationId":"desktop", "message":message,"profileId":"recorded","model":"gpt-6.1-sol"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().unwrap();
    let first: Value = wait_until("first approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!(
                "/api/input-requests/{}",
                first["requestId"].as_str().unwrap()
            ),
            Some(json!({"status":"submitted","values":{"decision":"allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let second: Value = wait_until("second approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["requestId"] != first["requestId"])
            .cloned()
    })
    .await;
    assert_eq!(std::fs::read_to_string(&effect).unwrap(), "first\n");
    let steering_path = format!("/api/runs/{id}/steer");
    let steering_input = json!({"message":"Keep both completed command results in your answer.","requestId":"during-approval"});
    let accepted = server
        .api
        .post(&steering_path, steering_input.clone())
        .await;
    assert_eq!(accepted["id"], id);
    assert!(matches!(
        accepted["state"].as_str(),
        Some("awaiting_input" | "awaiting_approval")
    ));
    assert_eq!(
        std::fs::read_to_string(&effect).unwrap(),
        "first\n",
        "steering is not shell approval"
    );
    let requests_before = llm.requests.lock().unwrap().len();
    server.crash().await;
    let mut server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let restored: Value = wait_until("restored approval", || async {
        let state = server.api.get(&format!("/api/runs/{id}")).await;
        assert_ne!(
            state["snapshot"]["state"], "failed",
            "recovery failed: {state}"
        );
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["requestId"] == second["requestId"])
            .cloned()
    })
    .await;
    assert_eq!(restored["runId"], id);
    let retry = server
        .api
        .post(&steering_path, steering_input.clone())
        .await;
    assert_eq!(retry["id"], id);
    assert_eq!(
        llm.requests.lock().unwrap().len(),
        requests_before,
        "pending tool batch must not be regenerated"
    );
    let path = format!(
        "/api/input-requests/{}",
        restored["requestId"].as_str().unwrap()
    );
    let decision = json!({"status":"submitted","values":{"decision":"allow"}});
    let (a, b) = tokio::join!(
        server.api.call(Method::POST, &path, Some(decision.clone())),
        server.api.call(Method::POST, &path, Some(decision))
    );
    assert_ne!(
        a.0.is_success(),
        b.0.is_success(),
        "answer is accepted once"
    );
    let done = wait_until("original run completion", || async {
        let run = server.api.get(&format!("/api/runs/{id}")).await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    assert_eq!(std::fs::read_to_string(&effect).unwrap(), "first\nsecond\n");
    let transcript = server.api.get("/api/conversations/desktop").await;
    let steering: Vec<_> = transcript["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["content"] == steering_input["message"])
        .collect();
    assert_eq!(
        steering.len(),
        1,
        "restart/retry must not duplicate accepted input"
    );
    assert_eq!(steering[0]["traceId"], done["snapshot"]["traceId"]);
    assert!(
        llm.requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request["messages"]
                .as_array()
                .is_some_and(
                    |messages| messages.iter().any(|message| message["role"] == "user"
                        && message["content"].as_str().map(strip_sent_header)
                            == steering_input["message"].as_str())
                        && messages
                            .iter()
                            .filter(|message| message["role"] == "tool")
                            .count()
                            >= 2
                )),
        "the same continuation must include steering and both completed results"
    );
    let trace_id = done["snapshot"]["traceId"].as_str().unwrap();
    let trace = server.api.get(&format!("/api/traces/{trace_id}")).await;
    assert_eq!(
        trace["root"]["span"]["status"], "ok",
        "completed recovery must stop its trace: {trace}"
    );
    assert_eq!(
        trace["root"]["span"]["endedAt"],
        done["snapshot"]["completedAt"]
    );
    assert!(trace["root"]["span"]["durationMs"].as_i64().is_some());
    write_artifact(
        "shell_approval_restart.json",
        &json!({"run":done,"approval":restored,"trace":trace}),
    );
    let message =
        json!({"tool":"bash","args":{"command":format!("echo denied >> {}",effect.display())}})
            .to_string();
    let (status, run) = server.api.call(Method::POST,"/api/runs",Some(json!({"conversationId":"desktop","message":message,"profileId":"recorded","model":"gpt-6.1-sol"}))).await;
    assert!(status.is_success(), "{run}");
    let denied_id = run["id"].as_str().unwrap();
    let pending: Value = wait_until("approval to cancel", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    server.crash().await;
    let server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let pending_id = pending["requestId"].as_str().unwrap();
    wait_until("restored cancellation", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["requestId"] == pending_id)
            .cloned()
    })
    .await;
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{pending_id}"),
            Some(json!({"status":"cancelled"})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    wait_until("cancelled approval turn to finish", || async {
        let run = server.api.get(&format!("/api/runs/{denied_id}")).await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    assert_eq!(std::fs::read_to_string(&effect).unwrap(), "first\nsecond\n");
}
