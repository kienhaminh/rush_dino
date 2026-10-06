//! Machine health: the host snapshot behind the desktop Machine page, the
//! operator-only cleanup of regenerable caches, and the whole-disk usage
//! scan. Production server, real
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
//! - CLI, HTTP and agent adapters disagree on the snapshot's shape;
//! - a usage scan follows a symlink out of its root;
//! - an agent run starts a scan (whole-disk I/O and privacy prompts);
//! - a listing path escapes the root through `..` or a shared prefix;
//! - a listing is not sorted by size, drops small entries instead of grouping
//!   them, or outgrows the inline bound and comes back empty;
//! - a rescan hides the previous result;
//! - an unreadable folder fails the scan instead of being counted.
use crate::support;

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
    assert_eq!(listed_ids, ["machine.status", "machine.usage"], "{listed}");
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
        "cargo test -p rushdino-cli --test it machine_health::\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}

async fn wait_for_scan(http: &Http, evidence: &mut Evidence) -> Value {
    for _ in 0..200 {
        let (_, usage) = http.invoke("machine.usage", 1, json!({})).await;
        if usage["data"]["scan"]["state"] == "done" {
            evidence.record("U.done", "http", usage.clone());
            return usage;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("scan did not finish");
}

fn names(listing: &Value) -> Vec<String> {
    listing["data"]["children"]
        .as_array()
        .unwrap_or_else(|| panic!("{listing}"))
        .iter()
        .map(|c| c["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disk_usage_scan_is_operator_started_sorted_and_bounded() {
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
    let root_dir = tempfile::tempdir().expect("scan root");
    let root = root_dir.path().canonicalize().unwrap();
    let outside_dir = tempfile::tempdir().expect("outside");
    write(&outside_dir.path().join("huge.bin"), 100 << 20);

    write(&root.join("big/a.bin"), 4 << 20);
    write(&root.join("big/nested/b.bin"), 2 << 20);
    write(&root.join("medium.bin"), 3 << 20);
    write(&root.join("small/c.bin"), 2 << 20);
    for i in 0..70 {
        let long = format!("{i:03}-{}", "x".repeat(200));
        write(&root.join("many").join(long), 1 << 20 | 4096);
    }
    for i in 0..40 {
        write(&root.join(format!("tiny-{i}.txt")), 10);
    }
    symlink(outside_dir.path(), root.join("link-out")).unwrap();
    let locked = root.join("locked");
    write(&locked.join("secret.bin"), 1 << 20);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    let port = free_port();
    let mut config = write_home(home, port, true, SECRET, Some(&llm));
    config.commands.machine_scan_root = Some(root.clone());
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let _server = start_server(home, config.clone()).await;
    let http = Http::new(port, Some(SECRET));
    let (_, conversation) = http
        .post("/api/conversations", &json!({"title": "disk usage"}))
        .await;
    let conversation = conversation["id"].as_str().unwrap().to_owned();

    // U01: before any scan the listing is idle, and an agent cannot start one.
    let (_, idle) = http.invoke("machine.usage", 1, json!({})).await;
    evidence.record("U01.idle", "http", idle.clone());
    assert_eq!(idle["status"], "succeeded", "{idle}");
    assert_eq!(idle["data"]["scan"]["state"], "idle", "{idle}");
    assert_eq!(idle["data"]["children"], json!([]), "{idle}");
    let agent_scan = agent_call(
        &http,
        &requests,
        &conversation,
        json!({"commandId": "machine.scan", "contractVersion": 1, "arguments": {}}),
    )
    .await;
    evidence.record("U01.agent_scan", "agent", agent_scan.clone());
    assert_error(&agent_scan, "unknown_command");
    let (_, still_idle) = http.invoke("machine.usage", 1, json!({})).await;
    assert_eq!(still_idle["data"]["scan"]["state"], "idle", "{still_idle}");

    // U02: the operator starts the scan.
    let (code, started) = http.invoke("machine.scan", 1, json!({})).await;
    evidence.record("U02.scan", "http", started.clone());
    assert_eq!(code, 200, "{started}");
    assert!(
        ["scanning", "done"].contains(&started["data"]["state"].as_str().unwrap()),
        "{started}"
    );
    let done = wait_for_scan(&http, &mut evidence).await;

    // U03: children are sorted by size, small entries are grouped, the link
    // is counted as a link, and the locked folder is counted as unreadable.
    let children = done["data"]["children"].as_array().unwrap();
    let sizes: Vec<u64> = children
        .iter()
        .map(|c| c["sizeBytes"].as_u64().unwrap())
        .collect();
    assert!(sizes.windows(2).all(|w| w[0] >= w[1]), "sorted: {done}");
    assert_eq!(names(&done)[0], "many", "{done}");
    let total: u64 = sizes.iter().sum();
    let listed = done["data"]["sizeBytes"].as_u64().unwrap();
    assert!(
        total <= listed && listed - total < 64 << 10,
        "children add up: {done}"
    );
    assert!(total < 100 << 20, "the link target is not counted: {done}");
    let group = children
        .iter()
        .find(|c| c["kind"] == "group")
        .expect("tiny files grouped");
    assert!(group["items"].as_u64().unwrap() >= 40, "{group}");
    let link = children
        .iter()
        .find(|c| c["name"] == "link-out")
        .map(|c| c["kind"].clone());
    assert!(
        link.is_none() || link == Some(json!("group")),
        "a link is never a folder: {done}"
    );
    assert!(
        done["data"]["scan"]["unreadable"].as_u64().unwrap() >= 1,
        "{done}"
    );
    assert_eq!(done["data"]["path"], root.display().to_string());

    // U04: drilling in resolves names from the scan, bounded and sorted.
    let (_, many) = http
        .invoke(
            "machine.usage",
            1,
            json!({"path": root.join("many").display().to_string()}),
        )
        .await;
    evidence.record("U04.many", "http", many.clone());
    assert_eq!(many["status"], "succeeded", "{many}");
    assert_eq!(many["truncated"], false, "{many}");
    let many_children = many["data"]["children"].as_array().unwrap();
    assert!(many_children.len() <= 51, "{many}");
    assert_eq!(many_children.last().unwrap()["kind"], "group", "{many}");
    assert!(many.to_string().len() < 32 << 10);
    let (_, big) = http
        .invoke(
            "machine.usage",
            1,
            json!({"path": root.join("big").display().to_string()}),
        )
        .await;
    assert_eq!(names(&big), ["a.bin", "nested"], "{big}");

    // U05: paths outside the root or through `..` are refused; unknown
    // folders are not found; nothing is read from disk for a listing.
    let sibling = format!("{}-evil", root.display());
    for bad in [
        "/".to_owned(),
        sibling,
        format!("{}/big/../..", root.display()),
        format!("{}/./big", root.display()),
    ] {
        let (_, refused) = http.invoke("machine.usage", 1, json!({"path": bad})).await;
        evidence.record("U05.refused", "http", refused.clone());
        assert_error(&refused, "invalid_arguments");
    }
    let (_, missing) = http
        .invoke(
            "machine.usage",
            1,
            json!({"path": root.join("nope").display().to_string()}),
        )
        .await;
    assert_error(&missing, "not_found");
    let (_, file) = http
        .invoke(
            "machine.usage",
            1,
            json!({"path": root.join("medium.bin").display().to_string()}),
        )
        .await;
    assert_error(&file, "not_found");

    // U06: an agent reads the finished scan through the command tool.
    let agent_usage = agent_call(
        &http,
        &requests,
        &conversation,
        json!({"commandId": "machine.usage", "contractVersion": 1, "arguments": {"path": root.join("big").display().to_string()}}),
    )
    .await;
    evidence.record("U06.agent_usage", "agent", agent_usage.clone());
    assert_eq!(agent_usage["status"], "succeeded", "{agent_usage}");
    assert_eq!(names(&agent_usage), ["a.bin", "nested"]);

    // U07: a rescan keeps serving the previous result until it finishes.
    write(&root.join("new.bin"), 16 << 20);
    let (_, rescan) = http.invoke("machine.scan", 1, json!({})).await;
    assert_ne!(
        rescan["data"]["startedAt"], started["data"]["startedAt"],
        "{rescan}"
    );
    let (_, during) = http.invoke("machine.usage", 1, json!({})).await;
    assert!(
        !names(&during).is_empty(),
        "previous result stays visible: {during}"
    );
    let after = wait_for_scan(&http, &mut evidence).await;
    assert!(names(&after).contains(&"new.bin".to_owned()), "{after}");

    // U08: the scan snapshot is persisted to disk, and a restarted server
    // loads it immediately without needing another scan.
    let snapshot_file = home.join("machine-disk-snapshot.json");
    assert!(snapshot_file.exists(), "snapshot file was written to disk");
    let port2 = free_port();
    let mut config2 = config.clone();
    config2.port = port2;
    let _server2 = start_server(home, config2).await;
    let http2 = Http::new(port2, Some(SECRET));
    let (_, loaded) = http2.invoke("machine.usage", 1, json!({})).await;
    assert_eq!(loaded["data"]["scan"]["state"], "done", "{loaded}");
    assert!(names(&loaded).contains(&"new.bin".to_owned()), "{loaded}");

    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let dir = write_evidence(
        "machine_disk_usage",
        &json!({"test": "machine_disk_usage", "commit": head_commit()}),
        &evidence.events,
        "cargo test -p rushdino-cli --test it machine_health::disk_usage\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}
