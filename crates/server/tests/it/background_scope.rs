//! A general background session runs as RushDino with the tools of its kind of
//! action, and a USD cap denies it where it only warns a typed Main turn.
//!
//! Failure modes this guards:
//! - a kind ends up with an empty or widened allow-list, or a name that is not a tool;
//! - the provider is offered a tool outside the list (Main's tools, `tool_search`);
//! - a call to a tool outside the list runs, or is refused without the run recording an error;
//! - the automation investigation can pause, delete or run an automation through `cron_manage`;
//! - the session prompt lists tools the session cannot call, or loses the UI-action note;
//! - the session keeps Main's interactive spend verdict and only warns past a USD cap;
//! - a typed Main turn is denied by the cap that only warns it.
//!
//! Writes `$CARGO_TARGET_TMPDIR/background_scope.json` and `background_scope_spend.json`.
use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::Method;
use rushdino_agent::BackgroundKind;
use rushdino_common::config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider};
use serde_json::{json, Value};

const EXPECTED: [(&str, &[&str]); 3] = [
    ("machine_review", &["command"]),
    ("disk_review", &["command"]),
    ("automation_investigation", &["cron_list", "cron_manage"]),
];

async fn run_background(h: &ToolHarness, kind: &str, message: &str) -> Value {
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(json!({"message": message, "title": kind, "kind": kind})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    h.api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await
}

/// Provider requests of the run whose user message is `message`.
fn requests_for(h: &ToolHarness, message: &str) -> Vec<Value> {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| {
            request["messages"].as_array().is_some_and(|all| {
                all.iter()
                    .any(|m| m["role"] == "user" && m["content"] == message)
            })
        })
        .cloned()
        .collect()
}

fn advertised(request: &Value) -> Vec<String> {
    let mut names: Vec<String> = request["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["function"]["name"].as_str().expect("name").to_owned())
        .collect();
    names.sort();
    names
}

/// The tool messages the model got back after its calls, in order.
fn tool_replies(request: &Value) -> Vec<String> {
    let all = request["messages"].as_array().expect("messages");
    let assistant = all
        .iter()
        .rposition(|m| m["role"] == "assistant")
        .expect("assistant tool calls");
    all[assistant + 1..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().expect("tool content").to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_kind_offers_only_its_tools_and_refuses_the_rest() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut artifact = json!({});

    assert_eq!(BackgroundKind::ALL.len(), EXPECTED.len());
    for (name, tools) in EXPECTED {
        let kind = BackgroundKind::parse(name).expect("known kind");
        assert!(!kind.tools().is_empty(), "{name} has no tools");
        assert_eq!(kind.tools(), tools, "{name}");
    }

    for (name, tools) in EXPECTED {
        let message = format!("Inspect for {name}.");
        let done = run_background(&h, name, &message).await;
        assert_eq!(done["state"], "completed", "{done}");
        let requests = requests_for(&h, &message);
        assert_eq!(requests.len(), 1, "{name}");
        assert_eq!(
            advertised(&requests[0]),
            tools,
            "{name} offered other tools"
        );
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("executing a UI action"), "{name}");
        assert!(!system.contains("bash"), "{name} prompt lists bash");
        assert!(
            !system.contains("agent_team"),
            "{name} prompt lists agent_team"
        );
        let session = done["sessionId"].as_str().expect("session id");
        let variant: String =
            sqlx::query_scalar("SELECT variant FROM conversation_epochs WHERE conversation_id=?")
                .bind(session)
                .fetch_one(h.state.pool().as_ref())
                .await
                .expect("the session is bound to an Epoch");
        assert_eq!(variant, "operator", "{name} does not run as RushDino");
        let history = h.api.get(&format!("/api/conversations/{session}")).await;
        assert_eq!(
            history["pendingChanges"], false,
            "{name} Epoch drifts from its own tools: {history}"
        );
        artifact[name] =
            json!({"advertised": advertised(&requests[0]), "epochId": history["epochId"]});
    }

    let refused = [
        ("plan", json!({"action": "list"})),
        ("bash", json!({"command": "echo outside"})),
        ("agent_team", json!({"action": "list"})),
        ("write", json!({"path": "outside.txt", "content": "x"})),
        ("coding_agent", json!({"prompt": "x"})),
        ("tool_search", json!({"query": "plan"})),
    ];
    let mut calls: Vec<Value> = refused
        .iter()
        .map(|(tool, args)| json!({"tool": tool, "args": args}))
        .collect();
    calls.push(json!({"tool": "command", "args": {
        "commandId": "catalog.list", "contractVersion": 1, "arguments": {}
    }}));
    let message = json!({"calls": calls}).to_string();
    let done = run_background(&h, "machine_review", &message).await;
    assert_eq!(done["state"], "completed", "{done}");
    let requests = requests_for(&h, &message);
    assert_eq!(requests.len(), 2, "one call round, then the answer");
    let replies = tool_replies(&requests[1]);
    assert_eq!(replies.len(), refused.len() + 1);
    for ((tool, _), reply) in refused.iter().zip(&replies) {
        assert!(reply.contains("tool not found"), "{tool} ran: {reply}");
    }
    assert!(
        replies.last().unwrap().contains("\"succeeded\""),
        "the allowed command did not run: {replies:?}"
    );
    let run_id = done["id"].as_str().unwrap();
    let detail = h.api.get(&format!("/api/runs/{run_id}")).await;
    let events = detail["events"].as_array().expect("events");
    for (tool, _) in &refused {
        assert!(
            events
                .iter()
                .any(|event| event["toolName"] == *tool && event["eventType"] == "tool_failed"),
            "the run did not record the refused {tool} call: {detail}"
        );
    }
    assert!(
        events
            .iter()
            .any(|event| event["toolName"] == "command" && event["eventType"] == "tool_finished"),
        "{detail}"
    );
    artifact["refusedCalls"] = json!({"replies": replies, "events": events});

    let job = h
        .api
        .post(
            "/api/cron",
            json!({
                "name": "Nightly report",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "report", "title": "Nightly report"},
                "enabled": true
            }),
        )
        .await;
    let job_id = job["id"].as_str().expect("job id");
    let writes = ["pause", "resume", "run_now", "delete"];
    let mut calls = vec![
        json!({"tool": "cron_list", "args": {}}),
        json!({"tool": "cron_manage", "args": {"action": "get", "jobId": job_id}}),
    ];
    calls.extend(
        writes.iter().map(
            |action| json!({"tool": "cron_manage", "args": {"action": action, "jobId": job_id}}),
        ),
    );
    let message = json!({"calls": calls}).to_string();
    let done = run_background(&h, "automation_investigation", &message).await;
    assert_eq!(done["state"], "completed", "{done}");
    let requests = requests_for(&h, &message);
    let replies = tool_replies(requests.last().unwrap());
    assert_eq!(replies.len(), 2 + writes.len());
    assert!(replies[0].contains("Nightly report"), "{}", replies[0]);
    assert!(
        replies[1].contains(job_id) && replies[1].contains("\"runs\""),
        "{}",
        replies[1]
    );
    for (action, reply) in writes.iter().zip(&replies[2..]) {
        assert!(
            reply.contains("may only read automations"),
            "{action} was not refused: {reply}"
        );
    }
    let after = h.api.get(&format!("/api/cron/{job_id}")).await;
    assert_eq!(after["job"]["state"], job["state"], "{after}");
    assert_eq!(after["job"]["updatedAt"], job["updatedAt"], "{after}");
    let runs = h.api.get(&format!("/api/cron/{job_id}/runs")).await;
    assert!(runs["items"].as_array().unwrap().is_empty(), "{runs}");
    artifact["automation"] = json!({"replies": replies, "jobAfter": after});

    write_artifact("background_scope.json", &artifact);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn usd_cap_denies_a_background_session_and_only_warns_a_typed_main_turn() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start_with_credentials(
        home.path(),
        |config| {
            let profile = &mut config.profiles[0];
            profile.provider_kind = Provider::OpenAI;
            profile.auth_method = AuthMethod::ApiKey;
            profile.default_model = "gpt-6-astra".to_owned();
            config.background_model.as_mut().unwrap().model = "gpt-6-astra".to_owned();
            profile.base_url = profile.base_url.take().map(|base| format!("{base}/v1"));
            config.limits = LimitsConfig {
                daily_usd_global: Some(0.0),
                ..Default::default()
            };
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".to_owned(),
                ProfileSecrets {
                    api_key: Some("test-key".to_owned()),
                    ..Default::default()
                },
            );
        },
    )
    .await;
    let ledger = |origin: &'static str| {
        let pool = h.state.pool().as_ref().clone();
        async move {
            sqlx::query_as::<_, (String, String, String)>(
                "SELECT decision, metering, COALESCE(source_id,'') FROM spend_ledger WHERE origin=?",
            )
            .bind(origin)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };

    let typed = h
        .api
        .send(
            Method::POST,
            "/api/chat",
            json!({"message": "Typed Main turn at the cap.", "conversation_id": "desktop"}),
        )
        .await;
    assert_eq!(typed["budgetExceeded"], true, "{typed}");
    assert_eq!(typed["status"], "completed", "{typed}");
    assert_eq!(
        ledger("interactive").await,
        [("warn".to_owned(), "usd".to_owned(), "desktop".to_owned())]
    );

    let prompt = "Review the machine at the cap.";
    let denied = run_background(&h, "machine_review", prompt).await;
    assert_eq!(denied["state"], "failed", "{denied}");
    assert!(
        denied["error"]
            .as_str()
            .is_some_and(|error| error.contains("spend cap")),
        "{denied}"
    );
    assert!(
        requests_for(&h, prompt).is_empty(),
        "a denied session reached the provider"
    );
    assert!(ledger("background").await.is_empty());

    h.api
        .send(
            Method::PATCH,
            "/api/config",
            json!({"limits": {"daily_usd_global": 100.0}}),
        )
        .await;
    let allowed = run_background(&h, "machine_review", prompt).await;
    assert_eq!(allowed["state"], "completed", "{allowed}");
    let rows = ledger("background").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "allow");
    assert_eq!(rows[0].1, "usd");
    assert_eq!(rows[0].2, allowed["conversationId"].as_str().unwrap());

    write_artifact(
        "background_scope_spend.json",
        &json!({"typed": typed, "denied": denied, "allowed": allowed}),
    );
    h.stop().await;
}
