//! Recovery of a claimed approval across an actual server restart.
use std::{path::Path, sync::Arc};

use reqwest::Method;
use rushdino_agent::{
    approval_checkpoint::{ApprovalCheckpointStore, UNKNOWN_EFFECT},
    system_broker::InputRequestResult,
    InputRequest,
};
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    self,
    server::{open_db, start_server_without_shell_fence, wait_until},
    tool_llm::serve_llm,
};

#[tokio::test]
async fn restart_after_claimed_approval_settles_run() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "fixture".into(),
        name: "fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:1/v1".into()),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "fixture".into(),
        model: "fixture".into(),
    });
    config.host = "127.0.0.1".into();
    config.port = support::free_port();
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "claimed-recovery-test-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        profiles: [(
            "fixture".into(),
            ProfileSecrets {
                api_key: Some("fixture".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let mut server = support::server::start_server(home.path(), config.port, secret).await;
    let pool = Arc::new(support::server::open_db(home.path()).await);
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('claimed-root','assistant','awaiting_input','test','openai','fixture','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(pool.clone());
    let request: InputRequest = serde_json::from_value(json!({
        "requestId":"claimed", "sessionId":"s", "conversationId":"c", "runId":"claimed-root", "createdAt":"t",
        "payload":{"spec":{"kind":"question", "title":"approval", "fields":[]}}
    })).unwrap();
    let checkpoint = json!({"run_id":"claimed-root", "react":{"started":{"0":true}}, "engine": {"messages": [], "user_msg_id": "message", "epoch_id": null, "is_telegram_group": false, "turn": "main", "session_id": "s", "conversation_id": "c", "user_input": "test", "provider_name": "openai", "model": "fixture", "thinking_level": null, "permission_task": null}});
    store.publish(&request, &checkpoint).await.unwrap();
    assert!(store
        .answer("claimed", &InputRequestResult::cancelled())
        .await
        .unwrap());
    assert!(store.claim("claimed").await.unwrap().is_some());
    store.save_chain("claimed-root", &checkpoint).await.unwrap();
    assert!(store
        .open_approvals("claimed-root")
        .await
        .unwrap()
        .is_empty());
    drop(store);
    pool.close().await;
    server.crash().await;
    let mut server = support::server::start_server(home.path(), config.port, secret).await;
    let run = server.api.get("/api/runs/claimed-root").await;
    assert!(
        matches!(
            run["snapshot"]["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        ),
        "run must settle after restart: {run}"
    );
    assert!(
        run["snapshot"]["error"]
            .as_str()
            .unwrap_or_default()
            .contains("outcome is unknown"),
        "claimed outcome should be reconciled: {run}"
    );
    server.stop_for_restart().await;
    let server = support::server::start_server(home.path(), config.port, secret).await;
    let again = server.api.get("/api/runs/claimed-root").await;
    assert_eq!(
        again["snapshot"]["state"], run["snapshot"]["state"],
        "restarting again must not change settlement"
    );
    server.kill().await;
}

fn configure_recorded_home(home: &Path, llm_base: &str, secret: &str) -> u16 {
    rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
    let port = support::free_port();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "recorded".into(),
        name: "recorded".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{llm_base}/v1")),
    }];
    config.agent.acknowledge_tool_work = false;
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "recorded".into(),
        model: "gpt-6.1-terra".into(),
    });
    config.knowledge_graph.enabled = false;
    config.host = "127.0.0.1".into();
    config.port = port;
    config.save_to_path(&home.join("config.toml")).unwrap();
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .unwrap();
    port
}

#[tokio::test]
async fn crash_between_claim_and_durable_launch_is_unknown_not_lost() {
    let home = tempfile::tempdir().unwrap();
    let (llm, llm_server) = serve_llm().await;
    let secret = "claim-crash-window-secret";
    let port = configure_recorded_home(home.path(), &llm_server.base, secret);
    let effect = home.path().join("claimed-crash-effect.txt");
    let hold_marker = home.path().join("durable-launch-held.marker");
    let mut server = start_server_without_shell_fence(
        home.path(),
        port,
        secret,
        &[(
            "RUSHDINO_IT_HOLD_DURABLE_LAUNCH",
            hold_marker.to_str().unwrap(),
        )],
    )
    .await;
    let message = json!({
        "calls": [{
            "tool": "bash",
            "args": {"command": format!("echo never-after-claim >> {}", effect.display())}
        }]
    })
    .to_string();
    let (status, run) = server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId": "desktop",
                "message": message,
                "profileId": "recorded",
                "model": "gpt-6.1-sol"
            })),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let approval: Value = wait_until("pending shell approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    let request_id = approval["requestId"].as_str().unwrap().to_owned();
    assert_eq!(approval["runId"], run_id);

    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{request_id}"),
            Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    wait_until("durable launch hold after claim", || async {
        hold_marker.exists().then_some(())
    })
    .await;

    let pool = open_db(home.path()).await;
    let claim_state: String =
        sqlx::query_scalar("SELECT state FROM approval_requests WHERE request_id=?")
            .bind(&request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(claim_state, "claimed");
    let inflight_before: String =
        sqlx::query_scalar("SELECT state FROM shell_inflight WHERE id=? AND run_id=?")
            .bind(&request_id)
            .bind(&run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(inflight_before, "running");
    let durable_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM durable_shells")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(durable_count, 0);
    assert!(!effect.exists(), "shell must not run before durable launch");
    assert!(
        !llm.requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.to_string().contains("[tool_error:bash]")),
        "durable launch must still be pending, not reported as a tool error to the model"
    );

    pool.close().await;
    server.crash().await;

    let server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let settled = wait_until("claimed run settlement", || async {
        let run = server.api.get(&format!("/api/runs/{run_id}")).await;
        matches!(
            run["snapshot"]["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        )
        .then_some(run)
    })
    .await;
    assert_eq!(settled["snapshot"]["state"], "failed", "{settled}");
    assert!(
        settled["snapshot"]["error"]
            .as_str()
            .unwrap_or_default()
            .contains("outcome is unknown"),
        "settled run must explain unknown outcome: {settled}"
    );
    let pending = server.api.get("/api/input-requests").await;
    assert!(
        pending["items"].as_array().unwrap().is_empty(),
        "no second approval card may be published: {pending}"
    );
    assert!(
        !effect.exists(),
        "claimed shell without durable launch must not run across restart"
    );

    let pool = Arc::new(open_db(home.path()).await);
    let inflight_state: String =
        sqlx::query_scalar("SELECT state FROM shell_inflight WHERE id=? AND run_id=?")
            .bind(&request_id)
            .bind(&run_id)
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(inflight_state, "unknown");
    let request_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE run_id=?")
            .bind(&run_id)
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(request_count, 1);
    let durable_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM durable_shells")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(durable_after, 0);
    let chain = ApprovalCheckpointStore::new(pool.clone())
        .chain_for_run(&run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(chain["react"]["completed"]["0"][0], UNKNOWN_EFFECT);
    assert_eq!(chain["react"]["completed"]["0"][4], "unknown");
    pool.close().await;
    server.kill().await;
}

#[tokio::test]
async fn repeated_restarts_keep_one_approval_root() {
    let home = tempfile::tempdir().unwrap();
    let (_llm, llm_server) = serve_llm().await;
    let secret = "repeated-restarts-secret";
    let port = configure_recorded_home(home.path(), &llm_server.base, secret);
    let effect = home.path().join("repeated-restarts-effect.txt");
    let mut server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let message = json!({
        "calls": [{
            "tool": "bash",
            "args": {"command": format!("echo approved-after-three-restarts >> {}", effect.display())}
        }]
    })
    .to_string();
    let (status, run) = server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId": "desktop",
                "message": message,
                "profileId": "recorded",
                "model": "gpt-6.1-sol"
            })),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let initial: Value = wait_until("initial pending approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    let request_id = initial["requestId"].as_str().unwrap().to_owned();
    assert_eq!(initial["runId"], run_id);

    for restart in 1..=3 {
        server.crash().await;
        server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
        let items = wait_until(
            &format!("pending approval after restart {restart}"),
            || async {
                let state = server.api.get(&format!("/api/runs/{run_id}")).await;
                assert_ne!(
                    state["snapshot"]["state"], "failed",
                    "recovery failed on restart {restart}: {state}"
                );
                let items = server.api.get("/api/input-requests").await["items"]
                    .as_array()?
                    .clone();
                (!items.is_empty()).then_some(items)
            },
        )
        .await;
        assert_eq!(
            items.len(),
            1,
            "restart {restart} must keep one card: {items:?}"
        );
        assert_eq!(items[0]["requestId"], request_id);
        assert_eq!(items[0]["runId"], run_id);
    }

    let pool = open_db(home.path()).await;
    let request_roots: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT request_id, run_id, state FROM approval_requests ORDER BY request_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        request_roots,
        vec![(request_id.clone(), run_id.clone(), "pending".into())]
    );
    let run_roots: Vec<String> =
        sqlx::query_scalar("SELECT id FROM runtime_runs WHERE kind='assistant'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(run_roots, vec![run_id.clone()]);
    pool.close().await;
    assert!(!effect.exists());

    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{request_id}"),
            Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let done = wait_until("run completion after third restart", || async {
        let run = server.api.get(&format!("/api/runs/{run_id}")).await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    assert_eq!(done["snapshot"]["id"], run_id);
    assert_eq!(
        std::fs::read_to_string(&effect).unwrap(),
        "approved-after-three-restarts\n"
    );
    assert!(server.api.get("/api/input-requests").await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    server.kill().await;
}

#[tokio::test]
async fn durable_bash_error_does_not_block_next_bash() {
    let home = tempfile::tempdir().unwrap();
    let (llm, llm_server) = serve_llm().await;
    let secret = "durable-bash-error-recovery-secret";
    let port = configure_recorded_home(home.path(), &llm_server.base, secret);
    let effect = home.path().join("second-bash-effect.txt");
    let server = start_server_without_shell_fence(home.path(), port, secret, &[]).await;
    let message = json!({
        "steps": [
            [{
                "tool": "bash",
                "args": {"command": "sleep 30", "timeoutSeconds": 1}
            }],
            [{
                "tool": "bash",
                "args": {
                    "command": format!(
                        "printf 'second-bash-after-timeout\\n' > {} && cat {}",
                        effect.display(),
                        effect.display()
                    )
                }
            }]
        ]
    })
    .to_string();
    let (status, run) = server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId": "desktop",
                "message": message,
                "profileId": "recorded",
                "model": "gpt-6.1-sol"
            })),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();

    let first_approval: Value = wait_until("first shell approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    let first_request_id = first_approval["requestId"].as_str().unwrap().to_owned();
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{first_request_id}"),
            Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");

    let second_approval: Value = wait_until("second shell approval", || async {
        let state = server.api.get(&format!("/api/runs/{run_id}")).await;
        assert_ne!(
            state["snapshot"]["state"], "completed",
            "run completed without executing second bash: {state}"
        );
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|item| item["requestId"].as_str() != Some(first_request_id.as_str()))
            .cloned()
    })
    .await;
    let second_request_id = second_approval["requestId"].as_str().unwrap().to_owned();
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{second_request_id}"),
            Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");

    let done = wait_until("run completion after second bash", || async {
        let run = server.api.get(&format!("/api/runs/{run_id}")).await;
        matches!(
            run["snapshot"]["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        )
        .then_some(run)
    })
    .await;
    assert_eq!(done["snapshot"]["state"], "completed", "{done}");
    assert_eq!(
        std::fs::read_to_string(&effect).unwrap(),
        "second-bash-after-timeout\n"
    );

    let final_request = llm
        .requests
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("provider request after step 2");
    let tool_messages: Vec<&str> = final_request["messages"]
        .as_array()
        .expect("messages in final provider request")
        .iter()
        .filter(|msg| msg["role"] == "tool")
        .filter_map(|msg| msg["content"].as_str())
        .collect();
    assert_eq!(tool_messages.len(), 2, "{tool_messages:?}");
    assert!(
        tool_messages[0].contains("shell_exec timed out"),
        "step 1 must report timeout: {:?}",
        tool_messages[0]
    );
    assert!(
        tool_messages[1].contains("second-bash-after-timeout")
            && !tool_messages[1].contains("shell_exec timed out"),
        "step 2 must report real stdout, not stale step-1 timeout: {:?}",
        tool_messages[1]
    );
    server.kill().await;
}
