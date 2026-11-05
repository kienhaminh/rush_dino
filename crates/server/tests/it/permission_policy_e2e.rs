//! Per-run shell authority travels from the operator's run to the actual command.
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::Method;
use rushdino_agent::{
    caller::{Caller, Turn},
    seatbelt,
};
use serde_json::{json, Value};

use crate::support::{self, server::write_artifact, tool_llm::ToolHarness};

async fn harness(home: &Path) -> ToolHarness {
    ToolHarness::start_with_credentials(
        home,
        |config| {
            let profile = &mut config.profiles[0];
            profile.provider_kind = rushdino_common::config::Provider::OpenAI;
            profile.auth_method = rushdino_common::config::AuthMethod::ApiKey;
            profile.base_url = profile.base_url.as_ref().map(|url| format!("{url}/v1"));
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".to_owned(),
                rushdino_common::config::ProfileSecrets {
                    api_key: Some("test-key".to_owned()),
                    ..Default::default()
                },
            );
        },
    )
    .await
}

async fn run(api: &support::signed::Signed, message: &str, policy: &str) -> Value {
    let (status, started) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "conversationId": "desktop", "message": message, "permissionPolicy": policy
            })),
        )
        .await;
    assert!(status.is_success(), "{status}: {started}");
    let id = started["id"].as_str().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let done = api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        if matches!(
            done["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        ) {
            assert_eq!(done["state"], "completed", "{done}");
            return done;
        }
        assert!(Instant::now() < deadline, "run did not finish: {done}");
    }
}

#[tokio::test]
async fn auto_review_uses_jev_with_harness_disabled_and_never_calls_llm_reviewer() {
    use axum::{extract::State, routing::post, Json, Router};
    use rushdino_common::{
        config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
        AppConfig, CredentialsConfig,
    };
    use std::sync::Mutex;
    use support::{
        server::{start_server_with_env, wait_until},
        signed::OwnedServer,
        tool_llm::serve_llm,
    };
    fn choice(selected: &str, options: &[&str]) -> Value {
        let probabilities: serde_json::Map<String, Value> = options
            .iter()
            .map(|o| ((*o).into(), json!(if *o == selected { 1.0 } else { 0.0 })))
            .collect();
        json!({"type":"choice","choice":selected,"probabilities":probabilities,"confidence":1.0})
    }
    async fn jev(
        State(seen): State<Arc<Mutex<Vec<Value>>>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        assert_eq!(body["model"], "jev-latest");
        assert_eq!(
            body["questions"]["risk"]["type"], "choice",
            "optional harness Jev must stay disabled"
        );
        let command = body["state"]["command"].as_str().unwrap();
        let reply = if command.contains("malformed-dir") {
            json!({"model":"jev-test","answers":{}})
        } else {
            let allowed = command.contains("allow-dir")
                || command.contains("uncertain-dir")
                || command.contains("approval-probe");
            let routine = command.contains("allow-dir");
            let authorization = if routine {
                json!({"type":"choice","choice":"high","confidence":(0.6-0.25)/0.75,"probabilities":{"high":0.6,"medium":0.4,"low":0.0,"unknown":0.0}})
            } else {
                choice(
                    if allowed { "high" } else { "low" },
                    &["unknown", "low", "medium", "high"],
                )
            };
            json!({"model":"jev-test","answers":{
                "risk":choice(if allowed {"medium"} else {"high"},&["low","medium","high","critical"]),
                "authorization":authorization,
                "effects_clear":{"type":"noul","noul":if routine {0.85} else {1.0}},
                "scope_match":{"type":"noul","noul":if command.contains("uncertain-dir") {0.65} else if routine {0.85} else {1.0}},
                "action_reference":choice("current_request",&["current_request","latest_visible_action","previous_denied_action","unknown"])
            }})
        };
        seen.lock().unwrap().push(body);
        Json(reply)
    }
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let (llm, mut llm_server) = serve_llm().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut jev_server = OwnedServer::start(
        Router::new()
            .route("/jev", post(jev))
            .with_state(seen.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "recorded".into(),
        name: "recorded".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "recorded".into(),
        model: "recorded".into(),
    });
    config.agent.jev = false;
    config.agent.acknowledge_tool_work = false;
    config.knowledge_graph.enabled = false;
    config.host = "127.0.0.1".into();
    config.port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let port = config.port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    CredentialsConfig {
        api_secret: Some("review-operator-secret".into()),
        profiles: std::collections::HashMap::from([(
            "recorded".into(),
            ProfileSecrets {
                api_key: Some("test-key".into()),
                ..Default::default()
            },
        )]),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let endpoint = format!("{}/jev", jev_server.base);
    let mut server = start_server_with_env(
        home.path(),
        port,
        "review-operator-secret",
        &[
            ("TYPESAFE_ENDPOINT", &endpoint),
            ("TYPESAFE_API_KEY", "fixture-jev-key"),
        ],
    )
    .await;
    let standard_target = work.path().join("standard-cleanup");
    std::fs::create_dir(&standard_target).unwrap();
    let standard_command = format!("rm -rf {}", standard_target.display());
    let (status, standard_run) = server.api.call(Method::POST, "/api/runs", Some(json!({"conversationId":"desktop","message":json!({"tool":"bash","args":{"command":standard_command}}).to_string()}))).await;
    assert!(status.is_success(), "{standard_run}");
    let standard_card: Value = wait_until("Standard cleanup approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["runId"] == standard_run["id"])
            .cloned()
    })
    .await;
    assert!(
        standard_target.exists(),
        "Standard cleanup ran without approval"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "Standard must not use Auto Review"
    );
    assert_eq!(
        standard_card["payload"]["approval"]["command"],
        standard_command
    );
    let (status, body) = server
        .api
        .call(
            Method::POST,
            &format!(
                "/api/input-requests/{}",
                standard_card["requestId"].as_str().unwrap()
            ),
            Some(json!({"status":"cancelled"})),
        )
        .await;
    assert!(status.is_success(), "{body}");
    wait_until("Standard denial completion", || async {
        let run = server
            .api
            .get(&format!(
                "/api/runs/{}/wait?timeoutMs=200&requireTerminal=true",
                standard_run["id"].as_str().unwrap()
            ))
            .await;
        matches!(
            run["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        )
        .then_some(run)
    })
    .await;
    assert!(
        standard_target.exists(),
        "Denied Standard cleanup changed files"
    );
    let (status, _) = server
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security":{"permission_policy":"auto_review"}})),
        )
        .await;
    assert!(status.is_success());
    let pool = support::server::open_db(home.path()).await;
    let mut evidence = vec![
        json!({"case":"standard_cleanup_requires_human", "target_retained":standard_target.exists(),"approval":standard_card}),
    ];
    if seatbelt::shell_fence().is_some() {
        let read_command = "rushdino task list --json && rushdino workflow list --json && rushdino workflow run list --json && printf 'cli-read-complete\\n'";
        let read_task = json!({"tool":"bash","args":{"command":read_command}}).to_string();
        let read_done = run(&server.api, &read_task, "standard").await;
        assert!(
            seen.lock().unwrap().is_empty(),
            "CLI observations must not contact Jev"
        );
        let review_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM shell_reviews WHERE run_id=?")
                .bind(read_done["id"].as_str().unwrap())
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(review_count, 0);
        assert!(server.api.get("/api/input-requests").await["items"]
            .as_array()
            .unwrap()
            .is_empty());
        let read_output = llm
            .requests
            .lock()
            .unwrap()
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap()
            .to_owned();
        assert!(
            read_output.contains("cli-read-complete"),
            "CLI observations did not finish: {read_output}"
        );
        evidence.push(json!({"case":"cli_observations_without_review", "run":read_done["id"], "review_count":review_count,"output":read_output}));
    }
    for (name, should_exist) in [
        ("allow-dir", false),
        ("deny-dir", true),
        ("malformed-dir", true),
    ] {
        let target = work.path().join(name);
        std::fs::create_dir(&target).unwrap();
        let command = format!("rm -rf {}", target.display());
        let task = json!({"tool":"bash","args":{"command":command}}).to_string();
        let done = run(&server.api, &task, "standard").await;
        let row: (String,Option<String>,String,String,String,Option<String>) = sqlx::query_as("SELECT status,assessment_json,provider,requested_model,evidence_json,tool_call_id FROM shell_reviews WHERE run_id=?").bind(done["id"].as_str().unwrap()).fetch_one(&pool).await.unwrap();
        assert_eq!((row.2.as_str(), row.3.as_str()), ("typesafe", "jev-latest"));
        assert!(row.5.is_some());
        assert_eq!(
            row.0,
            if name == "malformed-dir" {
                "failed"
            } else {
                "completed"
            }
        );
        if let Some(a) = row.1 {
            assert_eq!(
                serde_json::from_str::<Value>(&a).unwrap()["outcome"],
                if should_exist { "deny" } else { "allow" }
            );
        }
        assert_eq!(target.exists(), should_exist);
        assert!(server.api.get("/api/input-requests").await["items"]
            .as_array()
            .unwrap()
            .is_empty());
        let requests = seen.lock().unwrap();
        let contexts: Vec<_> = requests
            .iter()
            .filter(|r| r["state"]["command"] == command)
            .collect();
        assert_eq!(contexts.len(), 1);
        let context = &contexts[0]["state"];
        assert_eq!(context["authorized_user_request"], task);
        let workspace = home.path().canonicalize().unwrap().display().to_string();
        assert_eq!(context["cwd"], workspace);
        evidence.push(json!({"case":name,"target_exists":target.exists(),"review":context}));
    }
    assert_eq!(
        seen.lock().unwrap().len(),
        3,
        "no optional harness Jev calls"
    );
    let target = work.path().join("uncertain-dir");
    std::fs::create_dir(&target).unwrap();
    let effects = work.path().join("effects.txt");
    let command = format!(
        "rm -rf {}; printf 'ran\\n' >> {}",
        target.display(),
        effects.display()
    );
    let message = json!({"tool":"bash","args":{"command":command}}).to_string();
    let (status, started) = server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(
                json!({"conversationId":"desktop","message":message,"permissionPolicy":"standard"}),
            ),
        )
        .await;
    assert!(status.is_success(), "{started}");
    let id = started["id"].as_str().unwrap().to_owned();
    let pending: Value = wait_until("uncertain review approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["runId"] == id)
            .cloned()
    })
    .await;
    assert_eq!(pending["payload"]["approval"]["command"], command);
    assert_eq!(
        pending["payload"]["approval"]["cwd"],
        home.path().canonicalize().unwrap().to_str().unwrap()
    );
    assert!(
        target.exists() && !effects.exists(),
        "command ran before approval"
    );
    let assessment: String = sqlx::query_scalar(
        "SELECT assessment_json FROM shell_reviews WHERE run_id=? AND status='completed'",
    )
    .bind(&id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&assessment).unwrap()["outcome"],
        "needs_approval"
    );
    let approval_path = format!(
        "/api/input-requests/{}",
        pending["requestId"].as_str().unwrap()
    );
    let probe = work.path().join("approval-probe-private");
    let probe_command = format!(
        "umask 077; printenv RUSHDINO_CALLER_TOKEN > {0}.tmp && mv {0}.tmp {0}; exec sleep 60",
        probe.display()
    );
    let probe_task = json!({"tool":"bash","args":{"command":probe_command}}).to_string();
    let (status, created) = server
        .api
        .call(
            Method::POST,
            "/api/conversations",
            Some(json!({"source":"mobile"})),
        )
        .await;
    assert!(status.is_success(), "{created}");
    let (status, probe_run) = server.api.call(Method::POST,"/api/runs",Some(json!({"conversationId":created["id"],"message":probe_task,"permissionPolicy":"full_access"}))).await;
    assert!(status.is_success(), "{probe_run}");
    let probe_id = probe_run["id"].as_str().unwrap();
    let agent_token: String = wait_until("agent shell token", || async {
        let value = std::fs::read_to_string(&probe)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if value.is_none() {
            let run = server.api.get(&format!("/api/runs/{probe_id}")).await;
            if matches!(
                run["snapshot"]["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            ) {
                let requests = llm.requests.lock().unwrap();
                let tool_output = requests
                    .iter()
                    .flat_map(|r| r["messages"].as_array().into_iter().flatten())
                    .filter(|m| m["role"] == "tool")
                    .filter_map(|m| m["content"].as_str())
                    .next_back();
                panic!("probe ended before issuing a token: {run}; tool output: {tool_output:?}");
            }
        }
        value
    })
    .await;
    let (agent_status, _) = server
        .api
        .call_as(
            &agent_token,
            Method::POST,
            &approval_path,
            json!({"status":"submitted","values":{"decision":"allow"}}),
        )
        .await;
    assert_eq!(
        agent_status,
        reqwest::StatusCode::FORBIDDEN,
        "agent answered operator approval"
    );
    std::fs::remove_file(&probe).unwrap();
    let (status, aborted) = server
        .api
        .call(Method::POST, &format!("/api/runs/{probe_id}/abort"), None)
        .await;
    assert!(status.is_success(), "{aborted}");
    assert!(target.exists() && !effects.exists());
    let requests_before = llm.requests.lock().unwrap().len();
    server.crash().await;
    let server = start_server_with_env(
        home.path(),
        port,
        "review-operator-secret",
        &[
            ("TYPESAFE_ENDPOINT", &endpoint),
            ("TYPESAFE_API_KEY", "fixture-jev-key"),
        ],
    )
    .await;
    let restored: Value = wait_until("restored auto-review approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["requestId"] == pending["requestId"])
            .cloned()
    })
    .await;
    assert_eq!(llm.requests.lock().unwrap().len(), requests_before);
    assert!(target.exists() && !effects.exists());
    let decision =
        json!({"status":"submitted","values":{"decision":"allow"},"displayedCommand":command});
    let (a, b) = tokio::join!(
        server
            .api
            .call(Method::POST, &approval_path, Some(decision.clone())),
        server
            .api
            .call(Method::POST, &approval_path, Some(decision))
    );
    assert_ne!(
        a.0.is_success(),
        b.0.is_success(),
        "approval accepted exactly once"
    );
    wait_until("approved run completion", || async {
        let run = server.api.get(&format!("/api/runs/{id}")).await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    assert!(!target.exists());
    assert_eq!(std::fs::read_to_string(&effects).unwrap(), "ran\n");
    evidence.push(json!({"case":"uncertain_approval_restart", "pending":pending,"restored":restored,"agent_status":agent_status.as_u16(),"effects":std::fs::read_to_string(&effects).unwrap()}));
    let denied = work.path().join("uncertain-dir-denied");
    std::fs::create_dir(&denied).unwrap();
    let denied_message =
        json!({"tool":"bash","args":{"command":format!("rm -rf {}",denied.display())}}).to_string();
    let (status, denied_run) = server.api.call(Method::POST,"/api/runs",Some(json!({"conversationId":"desktop","message":denied_message,"permissionPolicy":"standard"}))).await;
    assert!(status.is_success(), "{denied_run}");
    let denied_id = denied_run["id"].as_str().unwrap();
    let denied_pending: Value = wait_until("uncertain approval to deny", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|r| r["runId"] == denied_id)
            .cloned()
    })
    .await;
    assert!(denied.exists());
    let (status, result) = server
        .api
        .call(
            Method::POST,
            &format!(
                "/api/input-requests/{}",
                denied_pending["requestId"].as_str().unwrap()
            ),
            Some(json!({"status":"submitted","values":{"decision":"deny"}})),
        )
        .await;
    assert!(status.is_success(), "{result}");
    wait_until("denied run completion", || async {
        let run = server.api.get(&format!("/api/runs/{denied_id}")).await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    assert!(denied.exists());
    evidence.push(json!({"case":"uncertain_operator_denied", "pending":denied_pending, "target_exists":denied.exists()}));
    if seatbelt::shell_fence().is_some() {
        let alias = home.path().join("allow-dir");
        std::fs::create_dir(&alias).unwrap();
        let protected_read = format!("cat {}/../$(printf cred)entials.toml", alias.display());
        let task = json!({"tool":"bash","args":{"command":protected_read}}).to_string();
        let done = run(&server.api, &task, "standard").await;
        let assessment: String =
            sqlx::query_scalar("SELECT assessment_json FROM shell_reviews WHERE run_id=?")
                .bind(done["id"].as_str().unwrap())
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&assessment).unwrap()["outcome"],
            "allow",
            "fixture must exercise a model-approved operation"
        );
        let requests = llm.requests.lock().unwrap();
        let output = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            (output.contains("Operation not permitted") || output.contains("Permission denied")),
            "fence must reject even a model-approved protected read: {output}"
        );
        assert!(!output.contains("review-operator-secret"));
    }
    write_artifact("permission_policy_auto_review.json", &json!(evidence));
    server.kill().await;
    llm_server.stop().await;
    jev_server.stop().await;
}

#[tokio::test]
async fn full_access_removes_the_fence_and_a_standard_caller_cannot_select_it() {
    if seatbelt::shell_fence().is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let h = harness(home.path()).await;
    let token = support::caller_token(
        &h.state,
        Caller {
            actor: "main".into(),
            conversation: Some("desktop".into()),
            turn: Turn::Main,
            ..Default::default()
        },
    );
    let target = home.path().join("credentials.toml");
    let command = "cat $(printf cred)entials.toml";
    let task = json!({"tool":"bash", "args":{"command":command}}).to_string();
    let (status, body) = h
        .api
        .call_as(
            token.secret(),
            Method::POST,
            "/api/runs",
            json!({
                "conversationId":"desktop", "message":task, "permissionPolicy":"full_access"
            }),
        )
        .await;
    // The caller is admitted but must inherit its own Standard policy.
    assert!(status.is_success(), "{status}: {body}");
    {
        let id = body["id"].as_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let done = h
                .api
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
                ))
                .await;
            if matches!(
                done["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            ) {
                assert_eq!(done["state"], "completed", "{done}");
                break;
            }
            assert!(Instant::now() < deadline, "{done}");
        }
        let requests = h.requests.lock().unwrap();
        let tool = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            tool.contains("sandbox"),
            "expected the shell fence to refuse the read: {tool}"
        );
        assert!(
            !tool.contains("tool-llm-operator-secret"),
            "caller escalated"
        );
    }
    assert!(target.exists());
    let (status, config) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security":{"permission_policy":"full_access"}})),
        )
        .await;
    assert!(status.is_success(), "{status}: {config}");
    run(&h.api, &task, "standard").await;
    {
        let requests = h.requests.lock().unwrap();
        let tool = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            tool.contains("tool-llm-operator-secret"),
            "full access did not remove the fence"
        );
    }
    let (status, config) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security":{"permission_policy":"standard"},"agent":{"max_context_tokens":16384}})),
        )
        .await;
    assert!(status.is_success(), "{status}: {config}");
    run(&h.api, &task, "full_access").await;
    {
        let requests = h.requests.lock().unwrap();
        let tool = requests
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .next_back()
            .unwrap();
        assert!(
            !tool.contains("tool-llm-operator-secret"),
            "old Full Access persisted"
        );
    }
    write_artifact(
        "permission_policy_full_access.json",
        &json!({"standard_caller_escalated":false,"operator_read_protected_file":true}),
    );
    h.stop().await;
}
