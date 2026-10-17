//! Typed JSON Workflow mappings and isolated agent-session ReAct execution.
//!
//! Writes successful and schema-invalid Workflow evidence to
//! `$CARGO_TARGET_TMPDIR/workflow_json_sessions.json`.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use crate::support::{
    self,
    server::write_artifact,
    signed::{OwnedServer, Signed},
};
use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

const SECRET: &str = "workflow-json-sessions-secret";
const TEMPLATE_INPUT_SCHEMA: &str = r#"{
  "type":"object",
  "properties":{"topic":{"type":"string"},"evidencePath":{"type":"string"}},
  "required":["topic","evidencePath"],
  "additionalProperties":false
}"#;
const EVIDENCE: &str = "The fixture reports that recovery improved by 18 percent.";
const REPORT: &str = "Done: recovery improved by 18 percent after the procedure.";
const FAILED_REPORT: &str = "Workflow chưa chạy xong; mở nó để xem bước bị lỗi.";

#[derive(Clone)]
struct Mock {
    requests: Arc<Mutex<Vec<Value>>>,
    reject_output: Arc<AtomicBool>,
}

fn content_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

fn latest_user(messages: &[Value]) -> String {
    messages
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .map(content_of)
        .unwrap_or_default()
}

fn content_reply(content: &str) -> String {
    let chunk = json!({
        "id":"workflow-json-session",
        "object":"chat.completion.chunk",
        "choices":[{"index":0,"delta":{"content":content},"finish_reason":"stop"}]
    });
    let usage = json!({
        "id":"workflow-json-session",
        "object":"chat.completion.chunk",
        "choices":[],
        "usage":{"prompt_tokens":20000,"completion_tokens":12,"total_tokens":20012}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn tool_reply(name: &str, arguments: Value) -> String {
    let chunk = json!({
        "id":"workflow-json-session",
        "object":"chat.completion.chunk",
        "choices":[{"index":0,"delta":{"tool_calls":[{
            "index":0,
            "id":format!("call_tool_{}", uuid::Uuid::new_v4().simple()),
            "type":"function",
            "function":{"name":name,"arguments":arguments.to_string()}
        }]},"finish_reason":"tool_calls"}]
    });
    let usage = json!({
        "id":"workflow-json-session",
        "object":"chat.completion.chunk",
        "choices":[],
        "usage":{"prompt_tokens":20000,"completion_tokens":4,"total_tokens":20004}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn verification_reply(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("workflow verifier request JSON");
    let outputs = request["inputs"]["outputs"]
        .as_object()
        .expect("verifier outputs");
    let (node, quote) = outputs.iter().next().expect("at least one node output");
    let criteria = request["criteria"]
        .as_array()
        .expect("verifier criteria")
        .iter()
        .map(|criterion| {
            json!({
                "criterion":criterion,
                "passed":true,
                "evidence":[{"nodeId":node,"quote":quote}]
            })
        })
        .collect::<Vec<_>>();
    content_reply(
        &json!({"passed":true,"criteria":criteria,"summary":"Evidence was checked."}).to_string(),
    )
}

async fn completion(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    mock.requests.lock().unwrap().push(body.clone());
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let user = latest_user(&messages);
    let user_json = serde_json::from_str::<Value>(&user).ok();
    let tools = body["tools"].as_array().cloned().unwrap_or_default();
    if !tools.is_empty() {
        if messages
            .iter()
            .any(|message| message["role"] == "tool" && content_of(message).contains(EVIDENCE))
        {
            let topic = user_json
                .as_ref()
                .and_then(|request| request["inputs"]["topic"].as_str())
                .unwrap_or_default();
            if mock.reject_output.load(Ordering::Relaxed) && topic == "non-json-output" {
                return content_reply("not JSON");
            }
            if mock.reject_output.load(Ordering::Relaxed) && topic == "invalid-output" {
                return content_reply(r#"{"notSummary":"invalid"}"#);
            }
            return content_reply(
                &json!({
                    "summary":format!("Recovery improved after the procedure. {}", "Supporting evidence. ".repeat(650)),
                    "evidence":EVIDENCE
                })
                .to_string(),
            );
        }
        return if names_in_tools(&body).contains(&"read") {
            tool_reply(
                "read",
                json!({"path":user_json.as_ref().map(|request| &request["inputs"]["evidencePath"])}),
            )
        } else {
            tool_reply("tool_search", json!({"query":"read"}))
        };
    }
    if user.starts_with("You are Dino, the user's assistant.") {
        if user.contains("did not complete successfully") {
            return content_reply(FAILED_REPORT);
        }
        return content_reply(REPORT);
    }
    verification_reply(&user)
}

struct Harness {
    api: Signed,
    state: rushdino_server::AppState,
    mock: Mock,
    app_server: OwnedServer,
    llm_server: OwnedServer,
}

impl Harness {
    async fn wait_for_result_message(&self, workflow_id: &str) -> String {
        for _ in 0..200 {
            let content: Option<String> = sqlx::query_scalar(
                "SELECT m.content FROM workflow_result_messages d JOIN messages m ON m.id=d.message_id WHERE d.work_id=?",
            )
            .bind(workflow_id)
            .fetch_optional(self.state.pool().as_ref())
            .await
            .expect("workflow result message");
            if let Some(content) = content {
                return content;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("workflow {workflow_id} posted no result message");
    }

    async fn start(home: &Path, evidence_path: String) -> Self {
        init::ensure_rushdino_dir_at(home).expect("initialize temporary home");
        let evidence_file = home.join(&evidence_path);
        std::fs::create_dir_all(evidence_file.parent().expect("evidence parent"))
            .expect("create evidence directory");
        std::fs::write(&evidence_file, format!("{EVIDENCE}\n")).expect("write evidence fixture");
        std::fs::write(
            home.join("agents/workflow-reader.md"),
            "---\nname: workflow-reader\ndescription: Reads Workflow evidence\ntools: read\n---\n\nRead the supplied evidence and return the requested JSON.\n",
        )
        .expect("write Workflow reader agent");

        let mock = Mock {
            requests: Arc::default(),
            reject_output: Arc::new(AtomicBool::new(true)),
        };
        let llm_server = OwnedServer::start(
            Router::new()
                .route("/v1/chat/completions", post(completion))
                .with_state(mock.clone()),
        )
        .await;
        let mut config =
            AppConfig::load_from_path(&home.join("config.toml")).expect("load temporary config");
        config.profiles = vec![ProviderProfile {
            id: "workflow-mock".to_owned(),
            name: "workflow-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: "gpt-6-astra".to_owned(),
            base_url: Some(format!("{}/v1", llm_server.base)),
        }];
        config.security.hmac_auth_enabled = true;
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "workflow-mock".to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                ..Default::default()
            },
        );
        let (app, state) = support::build_test_app_with_state(home, config, credentials).await;
        let app_server = OwnedServer::start(app).await;
        let api = Signed::new(app_server.base.clone(), SECRET);
        Self {
            api,
            state,
            mock,
            app_server,
            llm_server,
        }
    }

    async fn save_template(&self, name: &str, graph: Value) -> Value {
        self.api
            .post(
                "/api/workflow-templates/commands",
                json!({
                    "commandId":format!("save-{}",uuid::Uuid::new_v4().simple()),
                    "action":"template_save",
                    "name":name,
                    "expectedVersion":0,
                    "graph":graph,
                    "inputSchema":serde_json::from_str::<Value>(TEMPLATE_INPUT_SCHEMA).unwrap()
                }),
            )
            .await
    }

    async fn run_template(&self, template_id: &str, input: Value) -> Value {
        self.api
            .post(
                "/api/workflow-templates/commands",
                json!({
                    "commandId":format!("run-{}",uuid::Uuid::new_v4().simple()),
                    "action":"template_run",
                    "templateId":template_id,
                    "version":1,
                    "input":input
                }),
            )
            .await
    }

    async fn wait_for_state(&self, workflow_id: &str, expected: &str) -> Value {
        for _ in 0..300 {
            let detail = self.api.get(&format!("/api/workflows/{workflow_id}")).await;
            if detail["state"] == expected {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "Workflow ended before {expected}: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Workflow {workflow_id} never reached {expected}");
    }

    async fn stop(mut self) {
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.app_server.stop().await;
        self.llm_server.stop().await;
    }
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type":"object",
        "properties":properties,
        "required":required,
        "additionalProperties":false
    })
}

fn graph() -> Value {
    let input_schema = serde_json::from_str::<Value>(TEMPLATE_INPUT_SCHEMA).unwrap();
    let identity_input = object_schema(
        json!({"topic":{"type":"string"},"evidencePath":{"type":"string"}}),
        &["topic", "evidencePath"],
    );
    let identity_output = identity_input.clone();
    let session_input = object_schema(
        json!({"topic":{"type":"string"},"evidencePath":{"type":"string"},"mode":{"type":"string"}}),
        &["topic", "evidencePath", "mode"],
    );
    let session_output = object_schema(
        json!({"summary":{"type":"string"},"evidence":{"type":"string"}}),
        &["summary", "evidence"],
    );
    let summary_input = session_output.clone();
    json!({
        "schemaVersion":3,
        "objective":"Read supplied evidence and produce a typed summary",
        "criteria":["The evidence is summarized"],
        "maxConcurrency":1,
        "input":{},
        "inputSchema":input_schema,
        "nodes":[
            {
                "id":"identity_before",
                "capability":"function",
                "function":"json.identity",
                "instructions":"",
                "dependsOn":[],
                "inputs":[],"outputs":[],
                "inputSchema":identity_input,
                "outputSchema":identity_output,
                "timeoutSeconds":60,"maxAttempts":1
            },
            {
                "id":"session",
                "capability":"agent_session",
                "agentId":"workflow-reader",
                "instructions":"Read evidencePath and return JSON with summary and evidence. The evidence field must quote the supplied document.",
                "dependsOn":["identity_before"],
                "inputs":[],"outputs":[],
                "arguments":{"mode":"strict"},
                "inputSchema":session_input,
                "outputSchema":session_output,
                "timeoutSeconds":60,"maxAttempts":2
            },
            {
                "id":"identity_after",
                "capability":"function",
                "function":"json.identity",
                "instructions":"",
                "dependsOn":["session"],
                "inputs":[],"outputs":[],
                "inputSchema":summary_input.clone(),
                "outputSchema":summary_input,
                "timeoutSeconds":60,"maxAttempts":1
            }
        ],
        "edges":[
            {"from":"__input","to":"identity_before","mappings":[
                {"fromPointer":"/topic","toPointer":"/topic"},
                {"fromPointer":"/evidencePath","toPointer":"/evidencePath"}
            ]},
            {"from":"identity_before","to":"session","mappings":[
                {"fromPointer":"/topic","toPointer":"/topic"},
                {"fromPointer":"/evidencePath","toPointer":"/evidencePath"}
            ]},
            {"from":"session","to":"identity_after","mappings":[
                {"fromPointer":"/summary","toPointer":"/summary"},
                {"fromPointer":"/evidence","toPointer":"/evidence"}
            ]}
        ]
    })
}

fn names_in_tools(request: &Value) -> Vec<&str> {
    request["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect()
}

fn session_request(request: &Value, workflow_id: &str) -> bool {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "user")
        .any(|message| {
            serde_json::from_str::<Value>(&content_of(message))
                .ok()
                .is_some_and(|input| {
                    input["workflowId"] == workflow_id && input["nodeId"] == "session"
                })
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_sessions_map_typed_json_run_react_and_reject_invalid_output() {
    let home = tempfile::tempdir().expect("temporary home");
    let evidence_path = "documents/workflow-evidence.txt".to_owned();
    let h = Harness::start(home.path(), evidence_path.clone()).await;
    let saved = h.save_template("Typed evidence brief", graph()).await;
    let template_id = saved["templateId"].as_str().expect("template ID");

    let good_input = json!({"topic":"recovery procedure","evidencePath":evidence_path});
    let good_run = h.run_template(template_id, good_input.clone()).await;
    let good_id = good_run["workflowId"].as_str().expect("Workflow ID");
    let good = h.wait_for_state(good_id, "completed").await;
    let report = h.wait_for_result_message(good_id).await;
    assert_eq!(report, REPORT, "Dino reports the result as a plain message");
    let successful_attempts = sqlx::query(
        "SELECT attempt_id,node_id,status,input_json,output,error FROM workflow_attempts WHERE work_id=? ORDER BY node_id",
    )
    .bind(good_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("successful Workflow attempts");
    let session_attempt = successful_attempts
        .iter()
        .find(|row| row.get::<String, _>("node_id") == "session")
        .expect("session attempt");
    let verifier_attempt = successful_attempts
        .iter()
        .find(|row| row.get::<String, _>("node_id") == "__verify")
        .expect("verifier attempt");
    assert_eq!(session_attempt.get::<String, _>("status"), "succeeded");
    let typed_input: Value = serde_json::from_str(&session_attempt.get::<String, _>("input_json"))
        .expect("typed session input JSON");
    assert_eq!(
        typed_input,
        json!({"topic":"recovery procedure","evidencePath":evidence_path,"mode":"strict"})
    );
    let session_output = session_attempt
        .get::<Option<String>, _>("output")
        .expect("session output exists");
    let typed_output: Value = serde_json::from_str(&session_output).expect("session output JSON");
    assert_eq!(
        typed_output,
        json!({
            "summary":format!("Recovery improved after the procedure. {}", "Supporting evidence. ".repeat(650)),
            "evidence":EVIDENCE
        })
    );
    let final_attempt = successful_attempts
        .iter()
        .find(|row| row.get::<String, _>("node_id") == "identity_after")
        .expect("downstream identity attempt");
    assert_eq!(final_attempt.get::<String, _>("status"), "succeeded");
    let downstream_input: Value =
        serde_json::from_str(&final_attempt.get::<String, _>("input_json"))
            .expect("downstream typed input JSON");
    assert_eq!(downstream_input, typed_output);
    let session_id = format!(
        "workflow-session-{}",
        session_attempt.get::<String, _>("attempt_id")
    );
    let transcript: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT role,content,tool_calls FROM messages WHERE conversation_id=? ORDER BY created_at,id",
    )
    .bind(session_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("isolated session transcript");
    assert!(
        transcript.iter().any(|(role, content, tool_calls)| {
            (role == "assistant"
                && tool_calls
                    .as_deref()
                    .is_some_and(|calls| calls.contains("\"name\":\"read\"")))
                || (role == "tool" && content.contains(EVIDENCE))
        }),
        "the persisted ReAct transcript must include the read result: {transcript:?}"
    );

    let mock_requests = h.mock.requests.lock().unwrap().clone();
    let good_session_requests: Vec<_> = mock_requests
        .iter()
        .filter(|request| session_request(request, good_id))
        .collect();
    assert!(
        good_session_requests.iter().any(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "assistant" && message.get("tool_calls").is_some()
                }) && messages.iter().any(|message| {
                    message["role"] == "tool" && content_of(message).contains(EVIDENCE)
                })
            })
        }),
        "provider did not receive the assistant tool call and read result"
    );
    for request in &good_session_requests {
        let user = latest_user(request["messages"].as_array().unwrap());
        let delivered: Value = serde_json::from_str(&user).expect("session task JSON");
        assert_eq!(
            delivered["inputs"], typed_input,
            "session receives the assembled node input"
        );
    }
    assert!(good_session_requests
        .iter()
        .any(|request| names_in_tools(request).contains(&"read")));
    assert!(good_session_requests
        .iter()
        .all(|request| !names_in_tools(request).contains(&"write")));
    assert_eq!(
        good_session_requests.len(),
        3,
        "tool discovery, a read round and one final answer"
    );

    // Spans are written asynchronously: wait for the expected count.
    let traced_calls = |attempt: String, expected: i64| {
        let pool = h.state.pool().as_ref().clone();
        crate::support::eventually(
            move || {
                let pool = pool.clone();
                let attempt = attempt.clone();
                async move {
                    sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(*) FROM trace_spans WHERE kind='llm_call' AND node_attempt_id=?",
                    )
                    .bind(attempt)
                    .fetch_one(&pool)
                    .await
                    .expect("traced node calls")
                }
            },
            move |count| *count >= expected,
        )
    };
    assert_eq!(
        traced_calls(verifier_attempt.get::<String, _>("attempt_id"), 1).await,
        1,
        "the verifier's one call is traced"
    );
    assert_eq!(
        traced_calls(
            session_attempt.get::<String, _>("attempt_id"),
            good_session_requests.len() as i64
        )
        .await,
        good_session_requests.len() as i64,
        "each session model call is traced on its own"
    );

    let mut rejected_outputs = Vec::new();
    for topic in ["invalid-output", "non-json-output"] {
        h.mock.reject_output.store(true, Ordering::Relaxed);
        let invalid_run = h
            .run_template(
                template_id,
                json!({"topic":topic,"evidencePath":evidence_path}),
            )
            .await;
        let invalid_id = invalid_run["workflowId"]
            .as_str()
            .expect("invalid Workflow ID");
        let invalid = h.wait_for_state(invalid_id, "failed").await;
        assert_eq!(
            h.wait_for_result_message(invalid_id).await,
            FAILED_REPORT,
            "Dino reports the failed run"
        );
        let invalid_session = sqlx::query(
            "SELECT status,error FROM workflow_attempts WHERE work_id=? AND node_id='session'",
        )
        .bind(invalid_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("invalid session attempt");
        assert_eq!(invalid_session.get::<String, _>("status"), "failed");
        assert!(invalid_session
            .get::<Option<String>, _>("error")
            .unwrap_or_default()
            .contains("node_output_invalid"));
        let downstream_attempts: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM workflow_attempts WHERE work_id=? AND node_id='identity_after'",
        )
        .bind(invalid_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("downstream attempt count");
        assert_eq!(
            downstream_attempts, 0,
            "invalid output must block successor"
        );
        h.mock.reject_output.store(false, Ordering::Relaxed);
        h.api.post(
            &format!("/api/workflows/{invalid_id}/commands"),
            json!({"action":"retry","commandId":format!("retry-{topic}"),"expectedVersion":invalid["workflowVersion"]}),
        ).await;
        let recovered = h.wait_for_state(invalid_id, "completed").await;
        assert!(
            recovered["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|attempt| attempt["nodeId"] == "identity_after"
                    && attempt["status"] == "succeeded"),
            "a corrected retry must unlock the mapped successor"
        );
        rejected_outputs.push(
            json!({"case":topic,"workflow":invalid,"recovered":recovered,"downstreamAttemptCount":downstream_attempts}),
        );
    }

    write_artifact(
        "workflow_json_sessions.json",
        &json!({
            "successfulWorkflow":good,
            "successfulAttempts":successful_attempts.iter().map(|row| json!({
                "nodeId":row.get::<String,_>("node_id"),
                "status":row.get::<String,_>("status"),
                "input":row.get::<String,_>("input_json"),
                "output":row.get::<Option<String>,_>("output")
            })).collect::<Vec<_>>(),
            "sessionTranscript":transcript,
            "rejectedOutputs":rejected_outputs,
            "providerRequests":mock_requests
        }),
    );
    h.stop().await;
}

#[tokio::test]
async fn tasks_http_create_replay_revise_start_and_persist_result() {
    let home = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path(), "evidence.txt".into()).await;
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name":"Tasks Project","path":home.path()}),
        )
        .await;
    let schema = object_schema(json!({}), &[]);
    let task = json!({
        "schemaVersion":3,"objective":"Read task evidence","criteria":["The evidence is summarized"],
        "maxConcurrency":1,"input":{},"inputSchema":schema,"edges":[],
        "nodes":[{"id":"task","capability":"agent_session","agentId":"workflow-reader",
            "instructions":"Read evidencePath and return summary and evidence JSON.","dependsOn":[],"inputs":[],"outputs":[],
            "arguments":{"topic":"task","evidencePath":home.path().join("evidence.txt")},
            "inputSchema":object_schema(json!({"topic":{"type":"string"},"evidencePath":{"type":"string"}}), &["topic","evidencePath"]),
            "outputSchema":object_schema(json!({"summary":{"type":"string"},"evidence":{"type":"string"}}), &["summary","evidence"]),
            "timeoutSeconds":60,"maxAttempts":1}]
    });
    let payload = json!({"commandId":"task-create","expectedVersion":0,"projectId":project["id"],"graph":task});
    let unauth = reqwest::Client::new()
        .post(format!("{}/api/workflows", h.api.base))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);
    for (field, value) in [("projectId", json!("missing")), ("agent", json!("missing"))] {
        let mut invalid = payload.clone();
        if field == "agent" {
            invalid["graph"]["nodes"][0]["agentId"] = value;
        } else {
            invalid[field] = value;
        }
        let (status, _) = h
            .api
            .call(reqwest::Method::POST, "/api/workflows", Some(invalid))
            .await;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
    }
    let mut missing_agent = payload.clone();
    missing_agent["graph"]["nodes"][0]
        .as_object_mut()
        .unwrap()
        .remove("agentId");
    assert_eq!(
        h.api
            .call(reqwest::Method::POST, "/api/workflows", Some(missing_agent))
            .await
            .0,
        reqwest::StatusCode::BAD_REQUEST
    );
    let unbound = h
        .api
        .post("/api/projects", json!({"name":"No workspace"}))
        .await;
    let mut missing_workspace = payload.clone();
    missing_workspace["projectId"] = unbound["id"].clone();
    assert_eq!(
        h.api
            .call(
                reqwest::Method::POST,
                "/api/workflows",
                Some(missing_workspace)
            )
            .await
            .0,
        reqwest::StatusCode::BAD_REQUEST
    );
    let created = h.api.post("/api/workflows", payload.clone()).await;
    let work = created["workflowId"].as_str().unwrap();
    assert_eq!(created["state"], "queued");
    assert_eq!(
        h.api.post("/api/workflows", payload.clone()).await["replayed"],
        true
    );
    let mut altered = payload.clone();
    altered["graph"]["objective"] = json!("Changed identity");
    let (status, error) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(altered))
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    assert_eq!(error["error"], "command_content_conflict");
    let detail = h.api.get(&format!("/api/workflows/{work}")).await;
    assert_eq!(detail["projectId"], project["id"]);
    let admission: String = sqlx::query_scalar("SELECT admission_json FROM works WHERE work_id=?")
        .bind(work)
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert!(serde_json::from_str::<Value>(&admission).unwrap()["sourceRunId"].is_null());
    let path = format!("/api/workflows/{work}/commands");
    let mut revision = task.clone();
    revision["objective"] = json!("Edited task evidence");
    let revise =
        json!({"action":"revise","commandId":"task-edit","expectedVersion":1,"graph":revision});
    h.api.post(&path, revise.clone()).await;
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &path,
            Some(json!({"action":"start","commandId":"stale","expectedVersion":1})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    h.api
        .post(
            &path,
            json!({"action":"start","commandId":"task-start","expectedVersion":2}),
        )
        .await;
    let mut active_edit = revise;
    active_edit["commandId"] = json!("active-edit");
    active_edit["expectedVersion"] = json!(3);
    assert_eq!(
        h.api
            .call(reqwest::Method::POST, &path, Some(active_edit))
            .await
            .0,
        reqwest::StatusCode::CONFLICT
    );
    let completed = h.wait_for_state(work, "completed").await;
    assert_eq!(completed["objective"], "Edited task evidence");
    assert!(completed["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["nodeId"] == "task" && a["status"] == "succeeded"));
    let filtered = h
        .api
        .get(&format!(
            "/api/workflows?agentId=workflow-reader&projectId={}",
            project["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(filtered["items"][0]["workflowId"], work);
    assert_eq!(filtered["items"][0]["agentIds"], json!(["workflow-reader"]));
    write_artifact(
        "tasks_http.json",
        &json!({"created":created,"completed":completed,"filtered":filtered}),
    );
    h.stop().await;
}
