//! Machine health: the host snapshot behind the desktop Machine page and the
//! operator-only cleanup of regenerable caches. Production server, real
//! migrations, HMAC auth, the real `rushdino` CLI and the agent `command`
//! tool driven by a recorded LLM. The machine home is a disposable folder, so
//! the operator's real caches are never measured or touched.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/machine_health/`.
//!
//! Failure modes this guards:
//! - cleanup deletes outside its allowlisted folder: a path smuggled in as
//!   `targetId`, a symlink inside a cache followed to its target, or a cache
//!   folder that is itself a symlink;
//! - cleanup removes the cache folder itself instead of its contents;
//! - an agent run can see or invoke cleanup;
//! - a missing or unreadable cache folder fails the whole snapshot;
//! - reported sizes or freed bytes disagree with what is on disk;
//! - status omits host memory, disk or processes on a supported host;
//! - CLI, HTTP and agent adapters disagree on the snapshot's shape.
mod support;

use std::{
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use support::{
    assert_error, cli, free_port, head_commit, serve, start_server, write_evidence, write_home,
    Evidence, Http,
};

const SECRET: &str = "canary-operator-secret-machine-7a1d";
const TARGETS: [&str; 7] = [
    "user-caches",
    "user-logs",
    "xcode-derived-data",
    "simulator-caches",
    "npm-cache",
    "cargo-registry-cache",
    "trash",
];

type Requests = Arc<Mutex<Vec<Value>>>;

async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let chunk = if last["role"] == "tool" {
        json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": last["content"].as_str().unwrap_or("{}")},
        }]}, "finish_reason": "tool_calls"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn agent_call(http: &Http, requests: &Requests, conversation: &str, args: Value) -> Value {
    let before = requests.lock().unwrap().len();
    let (status, run) = http
        .post(
            "/api/runs",
            &json!({"message": args.to_string(), "conversationId": conversation}),
        )
        .await;
    assert_eq!(status, 200, "{run}");
    let run_id = run["id"].as_str().expect("run id").to_owned();
    let (status, waited) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{waited}");
    let requests = requests.lock().unwrap();
    let messages = requests[before..].last().expect("follow-up llm request")["messages"].clone();
    let content = messages
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_else(|| panic!("no tool result in {messages}"))
        .to_owned();
    serde_json::from_str(&content)
        .unwrap_or_else(|_| panic!("tool result is an envelope: {content}"))
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![7u8; bytes]).unwrap();
}

fn target<'a>(status: &'a Value, id: &str) -> &'a Value {
    status["data"]["cleanupTargets"]
        .as_array()
        .expect("cleanupTargets")
        .iter()
        .find(|t| t["id"] == id)
        .unwrap_or_else(|| panic!("target {id} in {status}"))
}

fn shape(status: &Value) -> Value {
    let data = &status["data"];
    json!({
        "keys": data.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()),
        "targets": data["cleanupTargets"].as_array().map(|t| t.iter().map(|t| t["id"].clone()).collect::<Vec<_>>()),
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machine_status_and_operator_cleanup_stay_inside_allowlisted_caches() {
    let mut evidence = Evidence::default();
    let requests: Requests = Arc::default();
    let llm = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;

    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let machine_dir = tempfile::tempdir().expect("machine home");
    let machine = machine_dir.path();
    let outside_dir = tempfile::tempdir().expect("outside");
    let outside = outside_dir.path().join("precious.txt");
    write(&outside, 4096);

    let caches = machine.join("Library/Caches");
    write(&caches.join("com.example.big/blob.bin"), 256 << 10);
    write(&caches.join("com.example.small/a.bin"), 8 << 10);
    write(&caches.join("loose.bin"), 16 << 10);
    symlink(&outside, caches.join("link-to-precious")).unwrap();
    symlink(outside_dir.path(), caches.join("link-to-outside-dir")).unwrap();
    write(&machine.join("Library/Logs/app.log"), 32 << 10);
    let derived = machine.join("Library/Developer/Xcode/DerivedData");
    std::fs::create_dir_all(derived.parent().unwrap()).unwrap();
    symlink(outside_dir.path(), &derived).unwrap();
    let locked = machine.join(".npm/_cacache");
    write(&locked.join("index/x"), 1024);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    let port = free_port();
    let mut config = write_home(home, port, true, SECRET, Some(&llm));
    config.commands.machine_home = Some(machine.to_path_buf());
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let _server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));

    // M01: the operator snapshot reports host, memory, disk and processes.
    let (code, status) = http.invoke("machine.status", 1, json!({})).await;
    evidence.record("M01.status", "http", status.clone());
    assert_eq!(code, 200, "{status}");
    assert_eq!(status["status"], "succeeded", "{status}");
    let data = &status["data"];
    assert!(data["host"]["cores"].as_u64().unwrap() >= 1, "{data}");
    assert!(
        data["host"]["loadAverage"]
            .as_array()
            .is_some_and(|l| l.len() == 3),
        "{data}"
    );
    assert!(data["memory"]["totalBytes"].as_u64().unwrap() > 0, "{data}");
    assert!(
        data["memory"]["usedBytes"].as_u64().unwrap()
            <= data["memory"]["totalBytes"].as_u64().unwrap(),
        "{data}"
    );
    assert!(data["disk"]["totalBytes"].as_u64().unwrap() > 0, "{data}");
    assert!(
        data["disk"]["availableBytes"].as_u64().unwrap()
            <= data["disk"]["totalBytes"].as_u64().unwrap(),
        "{data}"
    );
    for list in ["topCpu", "topMemory"] {
        let processes = data["processes"][list].as_array().expect(list);
        assert!(
            !processes.is_empty() && processes.len() <= 10,
            "{list}: {data}"
        );
        assert!(
            processes
                .iter()
                .all(|p| p["pid"].is_u64() && p["name"].is_string()),
            "{data}"
        );
    }
    let memory: Vec<u64> = data["processes"]["topMemory"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["memoryBytes"].as_u64().unwrap())
        .collect();
    assert!(
        memory.windows(2).all(|w| w[0] >= w[1]),
        "topMemory is sorted: {data}"
    );

    // M02: every allowlisted target is reported; missing and unreadable
    // folders do not fail the snapshot.
    let ids: Vec<&str> = data["cleanupTargets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, TARGETS, "{data}");
    let user_caches = target(&status, "user-caches");
    assert_eq!(user_caches["state"], "ok", "{user_caches}");
    assert_eq!(user_caches["entries"], 5, "{user_caches}");
    let size = user_caches["sizeBytes"].as_u64().unwrap();
    assert!(
        (280 << 10..(280 << 10) + 64 * 1024).contains(&size),
        "links count as links: {user_caches}"
    );
    assert_eq!(
        user_caches["largest"][0]["name"], "com.example.big",
        "{user_caches}"
    );
    assert_eq!(target(&status, "user-logs")["state"], "ok");
    assert_eq!(target(&status, "simulator-caches")["state"], "missing");
    assert_eq!(target(&status, "simulator-caches")["sizeBytes"], 0);
    let linked = target(&status, "xcode-derived-data");
    assert_eq!(
        linked["state"], "unreadable",
        "a symlinked target is refused: {linked}"
    );
    assert!(
        linked["reason"].as_str().unwrap().contains("symbolic link"),
        "{linked}"
    );
    let locked_target = target(&status, "npm-cache");
    assert_eq!(locked_target["state"], "unreadable", "{locked_target}");
    assert!(locked_target["reason"].is_string(), "{locked_target}");

    // M03: the CLI and the agent command tool return the same shape.
    let args = ["machine", "status", "--json"];
    let cli_status = cli(home, &args).await;
    evidence.cli("M03.status", &args, &cli_status);
    assert_eq!(cli_status.code, 0, "{}", cli_status.stderr);
    let cli_status = cli_status.envelope();
    assert_eq!(shape(&cli_status), shape(&status));

    let (code, conversation) = http
        .post("/api/conversations", &json!({"title": "machine health"}))
        .await;
    assert_eq!(code, 200, "{conversation}");
    let conversation = conversation["id"].as_str().unwrap().to_owned();
    let agent_status = agent_call(
        &http,
        &requests,
        &conversation,
        json!({"commandId": "machine.status", "contractVersion": 1, "arguments": {}}),
    )
    .await;
    evidence.record("M03.status", "agent", agent_status.clone());
    assert_eq!(agent_status["status"], "succeeded", "{agent_status}");
    assert_eq!(shape(&agent_status), shape(&status));

    // M04: agents neither see nor run cleanup.
    let agent_cleanup = agent_call(
        &http,
        &requests,
        &conversation,
        json!({"commandId": "machine.cleanup", "contractVersion": 1, "arguments": {"targetId": "user-caches"}}),
    )
    .await;
    evidence.record("M04.cleanup", "agent", agent_cleanup.clone());
    assert_error(&agent_cleanup, "unknown_command");
    let listed = agent_call(
        &http,
        &requests,
        &conversation,
        json!({"commandId": "catalog.list", "contractVersion": 1, "arguments": {"scope": "machine"}}),
    )
    .await;
    evidence.record("M04.catalog", "agent", listed.clone());
    let listed_ids: Vec<&str> = listed["data"]["items"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"))
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(listed_ids, ["machine.status"], "{listed}");
    assert!(caches.join("loose.bin").exists());

    // M05: targetId is an allowlist key, never a path.
    for bad in ["../../outside", "/tmp", "Library/Caches", ""] {
        let (_, refused) = http
            .invoke("machine.cleanup", 1, json!({"targetId": bad}))
            .await;
        evidence.record("M05.refused", "http", refused.clone());
        assert_error(&refused, "invalid_arguments");
    }
    let (_, refused) = http
        .invoke(
            "machine.cleanup",
            1,
            json!({"targetId": "xcode-derived-data"}),
        )
        .await;
    evidence.record("M05.symlinked", "http", refused.clone());
    assert_error(&refused, "path_denied");
    assert!(outside.exists(), "symlinked target left alone");

    // M06: the operator empties a cache: contents go, the folder and every
    // symlink target survive, freed bytes match the measured size.
    let (code, cleaned) = http
        .invoke("machine.cleanup", 1, json!({"targetId": "user-caches"}))
        .await;
    evidence.record("M06.cleanup", "http", cleaned.clone());
    assert_eq!(code, 200, "{cleaned}");
    assert_eq!(cleaned["status"], "succeeded", "{cleaned}");
    assert_eq!(cleaned["data"]["removedEntries"], 5, "{cleaned}");
    assert_eq!(cleaned["data"]["failedEntries"], 0, "{cleaned}");
    assert_eq!(cleaned["data"]["freedBytes"], size, "{cleaned}");
    assert!(caches.is_dir(), "the cache folder itself stays");
    assert_eq!(std::fs::read_dir(&caches).unwrap().count(), 0);
    assert!(outside.exists(), "symlink target survives");
    assert_eq!(std::fs::read(&outside).unwrap().len(), 4096);
    assert!(
        machine.join("Library/Logs/app.log").exists(),
        "other targets untouched"
    );

    let (_, after) = http.invoke("machine.status", 1, json!({})).await;
    evidence.record("M06.status", "http", after.clone());
    assert_eq!(target(&after, "user-caches")["sizeBytes"], 0, "{after}");

    // M07: cleaning a missing target is a no-op, not an error.
    let (_, missing) = http
        .invoke(
            "machine.cleanup",
            1,
            json!({"targetId": "simulator-caches"}),
        )
        .await;
    evidence.record("M07.missing", "http", missing.clone());
    assert_eq!(missing["status"], "succeeded", "{missing}");
    assert_eq!(missing["data"]["freedBytes"], 0, "{missing}");

    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let dir = write_evidence(
        "machine_health",
        &json!({"test": "machine_health", "commit": head_commit(), "targets": TARGETS}),
        &evidence.events,
        "cargo test -p rushdino-cli --test machine_health\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}
