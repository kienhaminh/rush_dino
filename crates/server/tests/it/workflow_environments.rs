//! A version 3 Workflow prepares an environment with `environment.create`, works in its
//! worktree from an agent session, checks it with `environment.probe` and hands it back with
//! `environment.release`. Sessions and functions refuse environments of other Workflows.
//!
//! Writes the Workflow evidence to `$CARGO_TARGET_TMPDIR/workflow_environments_e2e.json`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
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

const SECRET: &str = "workflow-environments-secret";
const SPEC: &str = r#"version = 1

[[services]]
name = "web"
run = "exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;

/// The parent checkout a session must not write.
#[derive(Clone, Default)]
struct Mock {
    parent: Arc<Mutex<PathBuf>>,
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

fn stream(delta: Value, finish: &str) -> String {
    let chunk = json!({
        "id":"workflow-environments",
        "object":"chat.completion.chunk",
        "choices":[{"index":0,"delta":delta,"finish_reason":finish}]
    });
    let usage = json!({
        "id":"workflow-environments",
        "object":"chat.completion.chunk",
        "choices":[],
        "usage":{"prompt_tokens":2000,"completion_tokens":8,"total_tokens":2008}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn tool_reply(name: &str, arguments: Value) -> String {
    stream(
        json!({"tool_calls":[{
            "index":0,
            "id":format!("call_{}", uuid::Uuid::new_v4().simple()),
            "type":"function",
            "function":{"name":name,"arguments":arguments.to_string()}
        }]}),
        "tool_calls",
    )
}

fn verification_reply(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("verifier request JSON");
    let (node, quote) = request["inputs"]["outputs"]
        .as_object()
        .and_then(|outputs| outputs.iter().next())
        .map(|(node, quote)| (node.clone(), quote.clone()))
        .expect("a node output");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| json!({"criterion":criterion,"passed":true,"evidence":[{"nodeId":node,"quote":quote}]}))
        .collect();
    stream(
        json!({"content":json!({"passed":true,"criteria":criteria,"summary":"checked"}).to_string()}),
        "stop",
    )
}

async fn completion(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let tools: Vec<&str> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    if tools.is_empty() {
        let user = messages
            .iter()
            .rev()
            .find(|message| message["role"] == "user")
            .map(content_of)
            .unwrap_or_default();
        return verification_reply(&user);
    }
    if messages
        .iter()
        .any(|message| message["role"] == "tool" && content_of(message).contains("status:"))
    {
        return stream(
            json!({"content":json!({"summary":"prototype written"}).to_string()}),
            "stop",
        );
    }
    if !tools.contains(&"bash") {
        return tool_reply("tool_search", json!({"query":"bash"}));
    }
    let parent = mock.parent.lock().unwrap().clone();
    tool_reply(
        "bash",
        json!({"command":format!(
            "printf prototype > prototype.txt; printf leak > '{}/leak.txt'; true",
            parent.display()
        )}),
    )
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn reference() -> Value {
    object(json!({"id":{"type":"string"}}), &["id"])
}

fn environment_output() -> Value {
    let text = json!({"type":"string"});
    let maybe = json!({"type":["string","null"]});
    object(
        json!({"id":text,"state":text,"url":maybe,"directUrl":maybe,"worktree":text,"branch":text,
               "baseCommit":text,"candidateCommit":maybe}),
        &[
            "id",
            "state",
            "url",
            "directUrl",
            "worktree",
            "branch",
            "baseCommit",
            "candidateCommit",
        ],
    )
}

fn function(
    id: &str,
    name: &str,
    depends: &[&str],
    arguments: Value,
    input: Value,
    output: Value,
) -> Value {
    json!({
        "id":id,"capability":"function","function":name,"instructions":"",
        "dependsOn":depends,"inputs":[],"outputs":[],"arguments":arguments,
        "inputSchema":input,"outputSchema":output,"timeoutSeconds":120,"maxAttempts":1
    })
}

fn session(depends: &[&str], arguments: Value) -> Value {
    json!({
        "id":"build","capability":"agent_session","agentId":"prototype-builder",
        "instructions":"Write prototype.txt in the workspace and return JSON with a summary.",
        "dependsOn":depends,"inputs":[],"outputs":[],"arguments":arguments,
        "inputSchema":object(json!({"environment":reference()}), &["environment"]),
        "outputSchema":object(json!({"summary":{"type":"string"}}), &["summary"]),
        "timeoutSeconds":120,"maxAttempts":1
    })
}

fn to_environment(from: &str, to: &str) -> Value {
    json!({"from":from,"to":to,"mappings":[{"fromPointer":"/id","toPointer":"/environment/id"}]})
}

fn delivery_graph() -> Value {
    let probe_output = object(
        json!({"environmentId":{"type":"string"},"status":{"type":"integer"},"body":{"type":"string"},
               "truncated":{"type":"boolean"},"candidateCommit":{"type":["string","null"]},
               "headCommit":{"type":"string"},"stale":{"type":"boolean"}}),
        &[
            "environmentId",
            "status",
            "body",
            "truncated",
            "candidateCommit",
            "headCommit",
            "stale",
        ],
    );
    let release_output = object(
        json!({"id":{"type":"string"},"state":{"type":"string"},"expiresAt":{"type":["string","null"]}}),
        &["id", "state", "expiresAt"],
    );
    json!({
        "schemaVersion":3,
        "objective":"Build a prototype in its own environment",
        "criteria":["The prototype answers"],
        "maxConcurrency":1,
        "input":{},
        "nodes":[
            function("prepare","environment.create",&[],json!({}),object(json!({}),&[]),environment_output()),
            session(&["prepare"], json!({"environment":{}})),
            function("probe","environment.probe",&["prepare","build"],json!({"environment":{},"path":"/"}),
                object(json!({"environment":reference(),"path":{"type":"string"}}),&["environment","path"]),probe_output),
            function("release","environment.release",&["prepare","probe"],json!({"environment":{},"ttlHours":1}),
                object(json!({"environment":reference(),"ttlHours":{"type":"integer"}}),&["environment","ttlHours"]),release_output)
        ],
        "edges":[
            to_environment("prepare","build"),
            to_environment("prepare","probe"),
            {"from":"build","to":"probe","mappings":[]},
            to_environment("prepare","release"),
            {"from":"probe","to":"release","mappings":[]}
        ]
    })
}

/// A Workflow that hands its session an environment it did not create.
fn foreign_session_graph(environment: &str) -> Value {
    json!({
        "schemaVersion":3,
        "objective":"Use another Workflow's environment",
        "criteria":["The prototype answers"],
        "maxConcurrency":1,
        "input":{},
        "nodes":[session(&[], json!({"environment":{"id":environment}}))],
        "edges":[]
    })
}

/// A Workflow that probes an environment it did not create.
fn foreign_probe_graph(environment: &str) -> Value {
    json!({
        "schemaVersion":3,
        "objective":"Probe another Workflow's environment",
        "criteria":["The prototype answers"],
        "maxConcurrency":1,
        "input":{},
        "nodes":[function("probe","environment.probe",&[],json!({"environment":{"id":environment},"path":"/"}),
            object(json!({"environment":reference(),"path":{"type":"string"}}),&["environment","path"]),
            json!({"type":"object"}))],
        "edges":[]
    })
}

struct Harness {
    api: Signed,
    state: rushdino_server::AppState,
    app_server: OwnedServer,
    llm_server: OwnedServer,
}

impl Harness {
    async fn start(home: &Path, mock: Mock) -> Self {
        init::ensure_rushdino_dir_at(home).expect("home");
        std::fs::write(
            home.join("agents/prototype-builder.md"),
            "---\nname: prototype-builder\ndescription: Builds prototypes\ntools: bash\n---\n\nBuild the prototype in the workspace.\n",
        )
        .expect("agent");
        let llm_server = OwnedServer::start(
            Router::new()
                .route("/v1/chat/completions", post(completion))
                .with_state(mock),
        )
        .await;
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "workflow-mock".to_owned(),
            name: "workflow-mock".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: "gpt-6-astra".to_owned(),
            base_url: Some(format!("{}/v1", llm_server.base)),
        }];
        config.security.hmac_auth_enabled = true;
        let supervisor = std::env::current_exe()
            .expect("test executable")
            .parent()
            .and_then(Path::parent)
            .expect("target directory")
            .join("rushdino-supervisor");
        assert!(
            supervisor.is_file(),
            "build the rushdino-supervisor helper before this test: {}",
            supervisor.display()
        );
        config.commands.process.supervisor_path = Some(supervisor);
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
            app_server,
            llm_server,
        }
    }

    /// Creates a Project Workflow and starts it.
    async fn run(&self, project: &str, graph: Value) -> String {
        let created = self
            .api
            .post(
                "/api/workflows",
                json!({"commandId":format!("create-{}", uuid::Uuid::new_v4().simple()),
                       "expectedVersion":0,"projectId":project,"graph":graph}),
            )
            .await;
        let id = created["workflowId"]
            .as_str()
            .unwrap_or_else(|| panic!("Workflow not created: {created}"))
            .to_owned();
        let started = self
            .api
            .post(
                &format!("/api/workflows/{id}/commands"),
                json!({"action":"start","commandId":format!("start-{id}"),
                       "expectedVersion":created["workflowVersion"]}),
            )
            .await;
        assert!(started.get("error").is_none(), "start: {started}");
        id
    }

    async fn settle(&self, id: &str) -> Value {
        for _ in 0..600 {
            let detail = self.api.get(&format!("/api/workflows/{id}")).await;
            if matches!(
                detail["state"].as_str(),
                Some("completed" | "failed" | "cancelled" | "unknown")
            ) {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Workflow {id} never settled");
    }

    async fn attempt(
        &self,
        workflow: &str,
        node: &str,
    ) -> (String, Option<String>, Option<String>) {
        let row = sqlx::query(
            "SELECT status,output,error FROM workflow_attempts WHERE work_id=? AND node_id=? \
             ORDER BY rowid DESC LIMIT 1",
        )
        .bind(workflow)
        .bind(node)
        .fetch_optional(self.state.pool().as_ref())
        .await
        .expect("attempt")
        .unwrap_or_else(|| panic!("no {node} attempt in {workflow}"));
        (row.get("status"), row.get("output"), row.get("error"))
    }

    async fn stop(mut self) {
        self.state.environments.stop_all().await;
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.app_server.stop().await;
        self.llm_server.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflows_prepare_work_in_probe_and_release_their_own_environment() {
    let home = tempfile::tempdir().expect("home");
    // Outside the temp directories, which every shell may write.
    let work = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("projects");
    let repo = work.path().join("shop");
    std::fs::create_dir_all(repo.join(".rushdino")).expect("repo");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    std::fs::write(repo.join("hello.txt"), "hello from main\n").expect("hello");
    std::fs::write(repo.join(".rushdino/environment.toml"), SPEC).expect("spec");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "init"]);
    let repo = repo.canonicalize().expect("canonical repo");
    let mock = Mock::default();
    *mock.parent.lock().unwrap() = repo.clone();
    let h = Harness::start(home.path(), mock).await;
    h.state.environments.set_proxy_port(28998);
    let project = h
        .api
        .post("/api/projects", json!({"name":"Shop","path":repo}))
        .await;
    let project = project["id"].as_str().expect("project id").to_owned();

    let delivery = h.run(&project, delivery_graph()).await;
    let detail = h.settle(&delivery).await;
    assert_eq!(detail["state"], "completed", "{detail}");

    let (_, prepared, _) = h.attempt(&delivery, "prepare").await;
    let prepared: Value = serde_json::from_str(&prepared.expect("prepare output")).unwrap();
    let id = prepared["id"].as_str().expect("environment id").to_owned();
    let worktree = PathBuf::from(prepared["worktree"].as_str().expect("worktree"));
    assert!(worktree.starts_with(&repo), "{}", worktree.display());
    let record = h.state.environments.get(&id).await.expect("environment");
    assert_eq!(record.owner.workflow_id.as_deref(), Some(delivery.as_str()));
    assert_eq!(record.owner.node_id.as_deref(), Some("prepare"));
    assert_eq!(
        std::fs::read_to_string(worktree.join("prototype.txt")).expect("prototype"),
        "prototype"
    );
    assert!(
        !repo.join("leak.txt").exists(),
        "an environment session must not write the parent checkout"
    );

    let (_, probed, _) = h.attempt(&delivery, "probe").await;
    let probed: Value = serde_json::from_str(&probed.expect("probe output")).unwrap();
    assert_eq!(probed["status"], 200, "{probed}");
    assert_eq!(probed["stale"], false);
    assert_eq!(probed["environmentId"], id.as_str());
    assert!(
        probed["body"]
            .as_str()
            .unwrap_or_default()
            .contains("prototype.txt"),
        "the probe sees the session's work: {probed}"
    );

    let (_, released, _) = h.attempt(&delivery, "release").await;
    let released: Value = serde_json::from_str(&released.expect("release output")).unwrap();
    assert_eq!(released["state"], "stopped");
    assert!(released["expiresAt"].is_string());
    let record = h
        .state
        .environments
        .get(&id)
        .await
        .expect("released environment");
    assert!(record.expires_at.is_some());

    let foreign_session = h.run(&project, foreign_session_graph(&id)).await;
    let refused_session = h.settle(&foreign_session).await;
    assert_eq!(refused_session["state"], "failed", "{refused_session}");
    assert!(
        refused_session.to_string().contains("another Workflow"),
        "{refused_session}"
    );
    let foreign_probe = h.run(&project, foreign_probe_graph(&id)).await;
    let refused_probe = h.settle(&foreign_probe).await;
    assert_eq!(refused_probe["state"], "failed", "{refused_probe}");
    let (_, _, probe_error) = h.attempt(&foreign_probe, "probe").await;
    assert!(
        probe_error
            .as_deref()
            .unwrap_or_default()
            .contains("another Workflow"),
        "{probe_error:?}"
    );

    write_artifact(
        "workflow_environments_e2e.json",
        &json!({
            "prepared":prepared,"probed":probed,"released":released,
            "foreignSession":refused_session["reason"],"foreignProbe":probe_error
        }),
    );
    h.stop().await;
}
