//! H07: immutable bounded execution artifacts (A10, A21). Production
//! `build_app_with_state`, real migrations and listeners, the real
//! `rushdino` binary, HMAC and task credentials, a recorded LLM at the HTTP
//! seam, and crash residue planted on disk while the server is stopped.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/artifacts/`.
//!
//! Failure modes this guards:
//! - a caller selects a server path, names an artifact ID, or overwrites
//!   stored bytes; a reused request ID stores different content;
//! - hashes, sizes or ranges differ between put, get, list and the bytes;
//! - an ID of another task (same or other project) is readable, listable, or
//!   distinguishable from a missing one, even when the bytes deduplicate, or
//!   through the operator joined to the other task or a foreign cursor;
//! - an operator or agent without a task creates ownerless artifacts;
//! - literal credentials, pattern secrets, task tokens or base64-wrapped
//!   secrets reach the database, blobs, receipts, logs or evidence;
//! - an oversize artifact, an exhausted task quota (also under concurrent
//!   puts) or an oversize body is accepted, leaves bytes behind, or crashes
//!   the server; deduplicated bytes escape the per-task quota;
//! - a result above the inline cap is returned unbounded, loses its status or
//!   error fields, or is truncated without saying so; a get or list response
//!   exceeds the cap;
//! - after a crash, temporary files or unreferenced blobs survive, referenced
//!   or pinned bytes are deleted, an interrupted put has no determinate
//!   receipt, or a committed put loses its receipt;
//! - expiry deletes bytes still referenced by another task's live artifact,
//!   or reveals expiry to a non-owner.
mod support;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use rushdino_common::{commands::CommandRequest, AppConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use support::{
    assert_error, cli_env, free_port, head_commit, serve, start_server, write_home, Evidence, Http,
    PROVIDER_KEY,
};

const SECRET: &str = "h07-operator-secret-5c1d";
const ARTIFACT_MAX: usize = 16 * 1024;
const TASK_MAX: usize = 48 * 1024;
const INLINE_MAX: usize = 2048;
const RANGE_MAX: usize = INLINE_MAX * 3 / 4;
const CHUNK: usize = 12 * 1024;

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
}

fn objective_of(content: &str) -> &str {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content)
}

/// The objective is a JSON list of `command` tool calls made in order;
/// anything else answers in plain text.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let objective = objective_of(messages[user]["content"].as_str().unwrap_or_default());
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let calls: Vec<Value> = serde_json::from_str(objective).unwrap_or_default();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": call.to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn tool_results(llm: &Llm, objective: &str) -> Vec<Value> {
    let requests = llm.requests.lock().unwrap();
    let last = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter().any(|m| {
                    m["role"] == "user"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| objective_of(c) == objective)
                })
            })
        })
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {objective}"));
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).expect("tool envelope"))
        .collect()
}

/// Test home with lowered artifact limits so they are reachable through
/// the 64 KiB argument bound and 64 admissions per task.
fn configure(home: &Path, port: u16, llm: &str) -> AppConfig {
    let mut config = write_home(home, port, true, SECRET, Some(llm));
    config.commands.artifact_max_bytes = ARTIFACT_MAX as u64;
    config.commands.task_artifact_max_bytes = TASK_MAX as u64;
    config.commands.inline_result_max_bytes = INLINE_MAX;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    config
}

fn envelope(command: &str, request_id: &str, arguments: Value) -> Value {
    json!({
        "protocolVersion": 1,
        "commandId": command,
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    })
}

fn rid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct Task {
    id: String,
    run: String,
    token: String,
}

impl Task {
    fn http(&self, port: u16) -> Http {
        Http::task(port, &self.token)
    }
}

async fn create_project(http: &Http, name: &str) -> (String, String) {
    let (status, project) = http.post("/api/projects", &json!({"name": name})).await;
    assert!(status == 200 || status == 201, "{project}");
    let id = project["id"].as_str().expect("project id").to_owned();
    let conversation = add_conversation(http, &id, name).await;
    (id, conversation)
}

async fn add_conversation(http: &Http, project: &str, title: &str) -> String {
    let (status, conversation) = http
        .post(
            &format!("/api/projects/{project}/conversations"),
            &json!({"title": title}),
        )
        .await;
    assert_eq!(status, 201, "{conversation}");
    conversation["id"].as_str().unwrap().to_owned()
}

async fn admit(http: &Http, project: &str, conversation: &str, objective: &str) -> Task {
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &json!({
                "protocolVersion": 1,
                "commandId": "exec.task",
                "contractVersion": 1,
                "requestId": rid(),
                "arguments": {
                    "projectId": project,
                    "conversationId": conversation,
                    "objective": objective,
                    "mode": "reasoning",
                },
            }),
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    Task {
        id: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
        run: admitted["data"]["runId"].as_str().unwrap().to_owned(),
        token: admitted["data"]["credential"]["token"]
            .as_str()
            .unwrap()
            .to_owned(),
    }
}

async fn wait_run(http: &Http, run_id: &str) -> Value {
    let (status, run) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{run}");
    run
}

async fn call(http: &Http, command: &str, request_id: &str, arguments: Value) -> (u16, Value) {
    http.post(
        "/api/commands/v1/invoke",
        &envelope(command, request_id, arguments),
    )
    .await
}

async fn put_text(http: &Http, content: &str) -> Value {
    let (status, put) = call(
        http,
        "artifact.put",
        &rid(),
        json!({"content": content, "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    assert_eq!(status, 200, "{put}");
    put
}

async fn get(http: &Http, id: &str, extra: Value) -> (u16, Value) {
    let mut arguments = json!({"artifactId": id});
    for (k, v) in extra.as_object().unwrap() {
        arguments[k] = v.clone();
    }
    call(http, "artifact.get", &rid(), arguments).await
}

/// Reassembles an artifact through bounded pages and checks every page.
async fn read_all(http: &Http, id: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut offset = 0u64;
    loop {
        let (status, page) = get(http, id, json!({"offsetBytes": offset})).await;
        assert_eq!(status, 200, "{page}");
        let data = &page["data"];
        assert!(page.to_string().len() < INLINE_MAX * 2, "page is bounded");
        let chunk = match data["contentEncoding"].as_str().unwrap() {
            "utf8" => data["content"].as_str().unwrap().as_bytes().to_vec(),
            "base64" => STANDARD.decode(data["content"].as_str().unwrap()).unwrap(),
            other => panic!("encoding {other}"),
        };
        assert_eq!(data["range"]["offsetBytes"], offset);
        assert_eq!(data["range"]["lengthBytes"], chunk.len());
        assert!(chunk.len() <= RANGE_MAX, "range clamped to {RANGE_MAX}");
        bytes.extend_from_slice(&chunk);
        match data["nextOffsetBytes"].as_u64() {
            Some(next) => {
                assert_eq!(page["truncated"], true, "{page}");
                assert_eq!(next, offset + chunk.len() as u64);
                offset = next;
            }
            None => {
                assert_eq!(data["range"]["sizeBytes"], bytes.len());
                return bytes;
            }
        }
    }
}

async fn list_all(http: &Http, extra: Value) -> Vec<String> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut arguments = extra.clone();
        arguments["limit"] = json!(2);
        if let Some(cursor) = &cursor {
            arguments["cursor"] = json!(cursor);
        }
        let (status, page) = call(http, "artifact.list", &rid(), arguments).await;
        assert_eq!(status, 200, "{page}");
        assert!(page.to_string().len() < INLINE_MAX * 2, "page is bounded");
        let items = page["data"]["items"].as_array().unwrap();
        assert!(items.len() <= 2);
        for item in items {
            ids.push(item["artifactId"].as_str().unwrap().to_owned());
        }
        match page["data"]["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => return ids,
        }
    }
}

/// Every file under `dir`, relative, excluding credentials.toml.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().is_some_and(|n| n != "credentials.toml") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn leaks(dir: &Path, canaries: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for path in files(dir) {
        let bytes = std::fs::read(&path).unwrap_or_default();
        for canary in canaries {
            if bytes
                .windows(canary.len())
                .any(|window| window == canary.as_bytes())
            {
                found.push(format!("{} in {}", &canary[..6], path.display()));
            }
        }
    }
    found
}

fn blob_path(home: &Path, digest: &str) -> PathBuf {
    home.join("command-artifacts")
        .join("blobs")
        .join(&digest[..2])
        .join(digest)
}

fn tmp_dir(home: &Path) -> PathBuf {
    home.join("command-artifacts").join("tmp")
}

fn scrub(text: &str, canaries: &[&str]) -> String {
    let mut out = text.to_owned();
    for canary in canaries {
        out = out.replace(canary, "<canary>");
    }
    let mut result = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find("rdtask_") {
        result.push_str(&rest[..at]);
        result.push_str("rdtask_<redacted>");
        rest = rest[at + 7..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    result.push_str(rest);
    result
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn artifacts_are_immutable_scoped_bounded_and_recoverable() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(llm.clone()),
    )
    .await;
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let config = configure(home, port, &llm_base);
    let server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");

    let (alpha, alpha_c1) = create_project(&http, "alpha").await;
    let alpha_c2 = add_conversation(&http, &alpha, "alpha second").await;
    let alpha_c3 = add_conversation(&http, &alpha, "alpha quota").await;
    let alpha_c4 = add_conversation(&http, &alpha, "alpha race").await;
    let (beta, beta_c1) = create_project(&http, "beta").await;
    let a = admit(&http, &alpha, &alpha_c1, "idle").await;
    let c = admit(&http, &alpha, &alpha_c2, "idle").await;
    let d = admit(&http, &alpha, &alpha_c3, "idle").await;
    let e = admit(&http, &alpha, &alpha_c4, "idle").await;
    let b = admit(&http, &beta, &beta_c1, "idle").await;
    for task in [&a, &b, &c, &d, &e] {
        assert_eq!(wait_run(&http, &task.run).await["state"], "completed");
    }
    let (ah, bh, ch) = (a.http(port), b.http(port), c.http(port));
    let a_state = tempfile::tempdir().expect("task state");
    let a_state_dir = a_state.path().to_str().unwrap().to_owned();
    let a_env = [
        ("RUSHDINO_TASK_TOKEN", a.token.as_str()),
        ("RUSHDINO_TASK_STATE_DIR", a_state_dir.as_str()),
    ];

    // A21.put: the CLI stores an immutable artifact with a stable hash.
    let hello = "hello world\n";
    let args = [
        "artifact",
        "put",
        "--content",
        hello,
        "--encoding",
        "utf8",
        "--mime-type",
        "text/plain",
        "--display-name",
        "notes.txt",
    ];
    let put_cli = cli_env(home, &a_env, &args).await;
    ev.cli("A21.put.cli", &args, &put_cli);
    assert_eq!(put_cli.code, 0, "{}\n{}", put_cli.stdout, put_cli.stderr);
    let hello_put = put_cli.envelope();
    let hello_data = &hello_put["data"];
    let hello_id = hello_data["artifactId"].as_str().unwrap().to_owned();
    assert!(hello_id.starts_with("art_"), "{hello_put}");
    assert!(
        !hello_id.contains(&sha(hello.as_bytes())[..12]),
        "opaque id"
    );
    assert_eq!(hello_data["sha256"], sha(hello.as_bytes()));
    assert_eq!(hello_data["sizeBytes"], hello.len());
    assert_eq!(hello_data["mimeType"], "text/plain");
    assert_eq!(hello_data["encoding"], "utf8");
    assert_eq!(hello_data["displayName"], "notes.txt");
    assert_eq!(hello_data["redacted"], false);
    assert_eq!(hello_data["taskId"], a.id);
    assert_eq!(hello_data["projectId"], alpha);
    assert_eq!(hello_data["invocationId"], hello_put["invocationId"]);
    assert!(hello_data["expiresAt"].is_string());
    assert!(
        !hello_put.to_string().contains("command-artifacts"),
        "no storage path"
    );
    assert_eq!(hello_put["artifacts"][0]["artifactId"], hello_id);
    assert_eq!(hello_put["artifacts"][0]["sha256"], sha(hello.as_bytes()));
    assert_eq!(hello_put["truncated"], false);

    // Same request ID replays; changed content under it conflicts.
    let fixed = rid();
    let second = json!({"content": "second\n", "encoding": "utf8", "mimeType": "text/plain"});
    let (status, first) = call(&ah, "artifact.put", &fixed, second.clone()).await;
    assert_eq!(status, 200, "{first}");
    let second_id = first["data"]["artifactId"].as_str().unwrap().to_owned();
    let (status, replay) = call(&ah, "artifact.put", &fixed, second.clone()).await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["data"]["artifactId"], second_id);
    let (status, overwrite) = call(
        &ah,
        "artifact.put",
        &fixed,
        json!({"content": "tampered\n", "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    ev.record(
        "A21.overwrite",
        "http",
        json!({"status": status, "body": overwrite}),
    );
    assert_eq!(status, 409, "{overwrite}");
    assert_error(&overwrite, "request_conflict");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM command_artifacts WHERE task_id = ?")
        .bind(&a.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 2, "replay and conflict stored nothing");

    // Caller paths, IDs and malformed inputs are refused.
    for (case, arguments) in [
        (
            "path",
            json!({"content": "x", "encoding": "utf8", "mimeType": "text/plain", "path": "/tmp/x"}),
        ),
        (
            "artifactId",
            json!({"content": "x", "encoding": "utf8", "mimeType": "text/plain", "artifactId": hello_id}),
        ),
        (
            "bad-base64",
            json!({"content": "***", "encoding": "base64", "mimeType": "application/octet-stream"}),
        ),
        (
            "bad-mime",
            json!({"content": "x", "encoding": "utf8", "mimeType": "../../etc/passwd"}),
        ),
        (
            "bad-encoding",
            json!({"content": "x", "encoding": "latin1", "mimeType": "text/plain"}),
        ),
    ] {
        let (status, refused) = call(&ah, "artifact.put", &rid(), arguments).await;
        ev.record(
            &format!("A21.refuse.{case}"),
            "http",
            json!({"status": status, "body": refused}),
        );
        assert_eq!(status, 400, "{case}: {refused}");
        assert_error(&refused, "invalid_arguments");
    }

    // Binary content round-trips with explicit encoding and hash.
    let binary: Vec<u8> = (0..=255u8).collect();
    let (status, bin) = call(
        &ah,
        "artifact.put",
        &rid(),
        json!({"content": STANDARD.encode(&binary), "encoding": "base64", "mimeType": "application/octet-stream"}),
    )
    .await;
    assert_eq!(status, 200, "{bin}");
    let bin_id = bin["data"]["artifactId"].as_str().unwrap().to_owned();
    assert_eq!(bin["data"]["sha256"], sha(&binary));
    assert_eq!(read_all(&ah, &bin_id).await, binary);

    // A21.get: full reads and explicit ranges carry the whole-file hash.
    let args = ["artifact", "get", "--artifact-id", &hello_id];
    let get_cli = cli_env(home, &a_env, &args).await;
    ev.cli("A21.get.cli", &args, &get_cli);
    assert_eq!(get_cli.code, 0, "{}", get_cli.stderr);
    let got = get_cli.envelope();
    assert_eq!(got["data"]["content"], hello);
    assert_eq!(got["data"]["contentEncoding"], "utf8");
    assert_eq!(got["data"]["artifact"]["sha256"], sha(hello.as_bytes()));
    assert_eq!(
        got["data"]["range"],
        json!({"offsetBytes": 0, "lengthBytes": hello.len(), "sizeBytes": hello.len()})
    );
    assert_eq!(got["data"]["truncated"], false);
    assert_eq!(got["data"]["nextOffsetBytes"], Value::Null);
    let (status, world) = get(&ah, &hello_id, json!({"offsetBytes": 6, "maxBytes": 5})).await;
    assert_eq!(status, 200, "{world}");
    assert_eq!(world["data"]["content"], "world");
    assert_eq!(world["data"]["range"]["offsetBytes"], 6);
    assert_eq!(world["data"]["range"]["lengthBytes"], 5);
    assert_eq!(world["data"]["nextOffsetBytes"], 11);
    let (status, beyond) = get(&ah, &hello_id, json!({"offsetBytes": 99})).await;
    assert_eq!(status, 400, "{beyond}");
    assert_error(&beyond, "invalid_arguments");

    // A10: a large artifact is served in clamped pages that reassemble.
    let large: String = (0..CHUNK)
        .map(|i| (b'a' + (i % 26) as u8) as char)
        .collect();
    let large_put = put_text(&ah, &large).await;
    let large_id = large_put["data"]["artifactId"].as_str().unwrap().to_owned();
    let (status, clamped) = get(&ah, &large_id, json!({"maxBytes": 1_000_000})).await;
    ev.record(
        "A10.range-clamp",
        "http",
        json!({"status": status, "range": clamped["data"]["range"], "truncated": clamped["truncated"], "next": clamped["data"]["nextOffsetBytes"]}),
    );
    assert_eq!(status, 200, "{clamped}");
    assert_eq!(clamped["truncated"], true);
    assert_eq!(clamped["data"]["truncated"], true);
    assert_eq!(clamped["data"]["range"]["lengthBytes"], RANGE_MAX);
    assert_eq!(clamped["data"]["range"]["sizeBytes"], CHUNK);
    let reassembled = read_all(&ah, &large_id).await;
    assert_eq!(sha(&reassembled), large_put["data"]["sha256"]);

    // A21.list: bounded pages with a stable cursor and provenance filter.
    let a_ids = list_all(&ah, json!({})).await;
    assert_eq!(
        a_ids,
        vec![
            hello_id.clone(),
            second_id.clone(),
            bin_id.clone(),
            large_id.clone()
        ]
    );
    let by_invocation = list_all(
        &ah,
        json!({"invocationId": hello_put["invocationId"].as_str().unwrap()}),
    )
    .await;
    assert_eq!(by_invocation, vec![hello_id.clone()]);
    let (status, first_page) = call(&ah, "artifact.list", &rid(), json!({"limit": 2})).await;
    assert_eq!(status, 200, "{first_page}");
    let a_cursor = first_page["data"]["nextCursor"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(first_page["data"]["usage"]["limitBytes"], TASK_MAX);
    let a_used = first_page["data"]["usage"]["storedBytes"].as_u64().unwrap();
    assert_eq!(
        a_used,
        (hello.len() + "second\n".len() + 256 + CHUNK) as u64
    );
    let (status, bad_cursor) = call(
        &ah,
        "artifact.list",
        &rid(),
        json!({"cursor": "not-a-cursor"}),
    )
    .await;
    assert_eq!(status, 400, "{bad_cursor}");
    assert_error(&bad_cursor, "invalid_arguments");

    // A21.cross-task: identical bytes, different owners, no shared access.
    let b_hello = put_text(&bh, hello).await;
    let b_hello_id = b_hello["data"]["artifactId"].as_str().unwrap().to_owned();
    assert_ne!(b_hello_id, hello_id);
    assert_eq!(b_hello["data"]["sha256"], hello_data["sha256"]);
    assert_eq!(b_hello["data"]["taskId"], b.id);
    let (status, foreign) = get(&bh, &hello_id, json!({})).await;
    let (missing_status, missing) =
        get(&bh, "art_00000000000000000000000000000000", json!({})).await;
    ev.record(
        "A21.cross-task",
        "http",
        json!({"foreign": {"status": status, "body": foreign}, "missing": {"status": missing_status, "body": missing}}),
    );
    assert_eq!(status, 404, "{foreign}");
    assert_error(&foreign, "not_found");
    assert_eq!(missing_status, 404);
    let mut foreign_error = foreign["error"].clone();
    let mut missing_error = missing["error"].clone();
    foreign_error["details"] = Value::Null;
    missing_error["details"] = Value::Null;
    assert_eq!(
        foreign_error, missing_error,
        "a foreign ID is indistinguishable"
    );
    assert!(!foreign.to_string().contains(&a.id), "{foreign}");
    let (status, same_project) = get(&ch, &hello_id, json!({})).await;
    assert_eq!(status, 404, "same project, other task: {same_project}");
    assert_error(&same_project, "not_found");
    let args = [
        "artifact",
        "get",
        "--artifact-id",
        &hello_id,
        "--task-id",
        &b.id,
    ];
    let joined_b = cli_env(home, &[], &args).await;
    ev.cli("A21.operator-joined-other", &args, &joined_b);
    assert_eq!(joined_b.code, 4, "{}", joined_b.stdout);
    assert_error(&joined_b.envelope(), "not_found");
    let args = [
        "artifact",
        "get",
        "--artifact-id",
        &hello_id,
        "--task-id",
        &a.id,
    ];
    let joined_a = cli_env(home, &[], &args).await;
    ev.cli("A21.operator-joined-owner", &args, &joined_a);
    assert_eq!(joined_a.code, 0, "{}", joined_a.stdout);
    assert_eq!(joined_a.envelope()["data"]["content"], hello);
    let args = ["artifact", "list"];
    let unbound = cli_env(home, &[], &args).await;
    ev.cli("A21.operator-unbound", &args, &unbound);
    assert_eq!(unbound.code, 4, "{}", unbound.stdout);
    assert_error(&unbound.envelope(), "task_not_found");
    let (status, ownerless) = http
        .post(
            "/api/commands/v1/invoke",
            &envelope(
                "artifact.put",
                &rid(),
                json!({"content": "x", "encoding": "utf8", "mimeType": "text/plain"}),
            ),
        )
        .await;
    assert_eq!(status, 404, "{ownerless}");
    assert_error(&ownerless, "task_not_found");
    assert_eq!(list_all(&bh, json!({})).await, vec![b_hello_id.clone()]);
    let (status, stolen) = call(&bh, "artifact.list", &rid(), json!({"cursor": a_cursor})).await;
    assert_eq!(status, 400, "{stolen}");
    assert_error(&stolen, "invalid_arguments");
    let (_, after) = call(&ah, "artifact.list", &rid(), json!({"limit": 1})).await;
    assert_eq!(
        after["data"]["usage"]["storedBytes"], a_used,
        "B's dedup did not touch A's quota"
    );

    // Criterion 2: secrets are redacted before hashing and persistence.
    let pattern_secret = ["AK", "IAQWERTYUIOPASDFGH"].concat();
    let wrapped = format!("config: {PROVIDER_KEY}\n");
    let wrapped_b64 = STANDARD.encode(wrapped.as_bytes());
    let secret_text = format!(
        "provider={PROVIDER_KEY}\noperator {SECRET}\naws {pattern_secret}\ntask {}\n",
        a.token
    );
    let canaries = [
        PROVIDER_KEY,
        SECRET,
        pattern_secret.as_str(),
        a.token.as_str(),
        wrapped_b64.as_str(),
    ];
    let secret_put = put_text(&ah, &secret_text).await;
    assert_eq!(secret_put["data"]["redacted"], true, "{secret_put}");
    let secret_id = secret_put["data"]["artifactId"]
        .as_str()
        .unwrap()
        .to_owned();
    let stored = read_all(&ah, &secret_id).await;
    assert_eq!(sha(&stored), secret_put["data"]["sha256"]);
    assert_ne!(sha(&stored), sha(secret_text.as_bytes()));
    let stored_text = String::from_utf8(stored).unwrap();
    assert!(stored_text.contains("[REDACTED"), "{stored_text}");
    let (status, wrapped_put) = call(
        &ah,
        "artifact.put",
        &rid(),
        json!({"content": wrapped_b64, "encoding": "base64", "mimeType": "text/plain"}),
    )
    .await;
    assert_eq!(status, 200, "{wrapped_put}");
    assert_eq!(wrapped_put["data"]["redacted"], true);
    let wrapped_id = wrapped_put["data"]["artifactId"]
        .as_str()
        .unwrap()
        .to_owned();
    let unwrapped = read_all(&ah, &wrapped_id).await;
    assert!(!String::from_utf8_lossy(&unwrapped).contains(PROVIDER_KEY));
    let (status, echoed) = call(
        &ah,
        "artifact.put",
        &rid(),
        json!({"content": format!("{PROVIDER_KEY}!!"), "encoding": "base64", "mimeType": "text/plain"}),
    )
    .await;
    assert_eq!(status, 400, "{echoed}");
    assert!(
        !echoed.to_string().contains(PROVIDER_KEY),
        "errors never echo content"
    );
    ev.record(
        "A21.redaction",
        "http",
        json!({"put": secret_put, "wrapped": wrapped_put["data"], "stored": stored_text}),
    );

    // A10: per-artifact, aggregate and body limits refuse explicitly.
    let tmp_before = files(&tmp_dir(home)).len();
    let oversize: String = "z".repeat(ARTIFACT_MAX + 1);
    let (status, too_big) = call(
        &d.http(port),
        "artifact.put",
        &rid(),
        json!({"content": oversize, "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    ev.record(
        "A10.artifact-limit",
        "http",
        json!({"status": status, "error": too_big["error"]}),
    );
    assert_eq!(status, 413, "{too_big}");
    assert_error(&too_big, "payload_too_large");
    assert_eq!(too_big["error"]["details"]["limitBytes"], ARTIFACT_MAX);
    assert_eq!(too_big["error"]["details"]["sizeBytes"], ARTIFACT_MAX + 1);
    assert!(
        !blob_path(home, &sha(oversize.as_bytes())).exists(),
        "refused bytes are not kept"
    );
    let (status, over_args) = call(
        &d.http(port),
        "artifact.put",
        &rid(),
        json!({"content": "y".repeat(70 * 1024), "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    assert_eq!(status, 413, "{over_args}");
    assert_error(&over_args, "payload_too_large");
    let (status, body_limit) = d
        .http(port)
        .send(
            "POST",
            "/api/commands/v1/invoke",
            Some(vec![b' '; 3 * 1024 * 1024]),
        )
        .await;
    ev.record("A10.body-limit", "http", json!({"status": status}));
    assert_eq!(status, 413, "an oversize body is refused before parsing");
    assert_error(&body_limit, "payload_too_large");
    let (status, drained) = d
        .http(port)
        .send(
            "POST",
            "/api/commands/v1/invoke",
            Some(vec![b' '; 12 * 1024 * 1024]),
        )
        .await;
    ev.record("A10.body-limit-drained", "http", json!({"status": status}));
    assert_eq!(status, 413, "{drained}");
    assert_error(&drained, "payload_too_large");
    let dh = d.http(port);
    let chunk_of = |c: char| c.to_string().repeat(CHUNK);
    for c in ['p', 'q', 'r', 's'] {
        put_text(&dh, &chunk_of(c)).await;
    }
    let (status, quota) = call(
        &dh,
        "artifact.put",
        &rid(),
        json!({"content": chunk_of('t'), "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    ev.record(
        "A10.task-quota",
        "http",
        json!({"status": status, "error": quota["error"]}),
    );
    assert_eq!(status, 409, "{quota}");
    assert_error(&quota, "limit_exceeded");
    assert_eq!(quota["error"]["details"]["storedBytes"], TASK_MAX);
    assert_eq!(quota["error"]["details"]["limitBytes"], TASK_MAX);
    assert_eq!(quota["error"]["details"]["requestedBytes"], CHUNK);
    let (status, dedup_quota) = call(
        &dh,
        "artifact.put",
        &rid(),
        json!({"content": chunk_of('p'), "encoding": "utf8", "mimeType": "text/plain"}),
    )
    .await;
    assert_eq!(status, 409, "deduplicated bytes still count: {dedup_quota}");
    assert_error(&dedup_quota, "limit_exceeded");

    // Concurrent puts never overrun the quota.
    let eh = Arc::new(e.http(port));
    let racers: Vec<_> = (0..8)
        .map(|i| {
            let eh = eh.clone();
            tokio::spawn(async move {
                call(
                    &eh,
                    "artifact.put",
                    &rid(),
                    json!({"content": format!("{i}").repeat(CHUNK), "encoding": "utf8", "mimeType": "text/plain"}),
                )
                .await
            })
        })
        .collect();
    let mut outcomes = Vec::new();
    for racer in racers {
        outcomes.push(racer.await.unwrap());
    }
    let stored_ok = outcomes.iter().filter(|(s, _)| *s == 200).count();
    let refused = outcomes
        .iter()
        .filter(|(s, body)| *s == 409 && body["error"]["code"] == "limit_exceeded")
        .count();
    ev.record(
        "A10.concurrent-quota",
        "http",
        json!({"stored": stored_ok, "refused": refused}),
    );
    assert_eq!(
        (stored_ok, refused),
        (TASK_MAX / CHUNK, 8 - TASK_MAX / CHUNK)
    );
    let e_bytes: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(size_bytes), 0) FROM command_artifacts WHERE task_id = ?",
    )
    .bind(&e.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(e_bytes as usize, TASK_MAX);
    assert_eq!(
        files(&tmp_dir(home)).len(),
        tmp_before,
        "no temporary bytes left"
    );
    let (status, health) = http
        .post(
            "/api/commands/v1/invoke",
            &envelope("system.health", &rid(), json!({})),
        )
        .await;
    assert_eq!(status, 200, "server still answers: {health}");

    // A10.spill: a result above the inline cap becomes an artifact
    // reference; status and error fields stay inline.
    let (status, spilled) =
        call(&ah, "catalog.list", &rid(), json!({"availableOnly": false})).await;
    ev.record(
        "A10.spill",
        "http",
        json!({"status": status, "body": spilled}),
    );
    assert_eq!(status, 200, "{spilled}");
    assert_eq!(spilled["status"], "succeeded");
    assert_eq!(spilled["error"], Value::Null);
    assert_eq!(spilled["truncated"], true);
    assert_eq!(spilled["data"]["truncated"], true);
    let original = spilled["data"]["originalBytes"].as_u64().unwrap();
    assert!(original as usize > INLINE_MAX, "{spilled}");
    let spill_id = spilled["data"]["artifact"]["artifactId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(spilled["artifacts"][0]["artifactId"], spill_id);
    assert!(spilled.to_string().len() < INLINE_MAX, "bounded envelope");
    let full = read_all(&ah, &spill_id).await;
    assert_eq!(full.len() as u64, original);
    assert_eq!(sha(&full), spilled["data"]["artifact"]["sha256"]);
    let full: Value = serde_json::from_slice(&full).expect("spilled data is JSON");
    assert!(full["items"].is_array(), "{full}");
    let (status, no_owner) = http
        .post(
            "/api/commands/v1/invoke",
            &envelope("catalog.list", &rid(), json!({"availableOnly": false})),
        )
        .await;
    assert_eq!(status, 200, "{no_owner}");
    assert_eq!(no_owner["truncated"], true);
    assert_eq!(no_owner["data"]["artifact"], Value::Null);
    assert_eq!(no_owner["data"]["reason"], "no_task");
    assert_eq!(no_owner["data"]["originalBytes"], original);
    let (status, full_quota) =
        call(&dh, "catalog.list", &rid(), json!({"availableOnly": false})).await;
    assert_eq!(status, 200, "{full_quota}");
    assert_eq!(full_quota["status"], "succeeded");
    assert_eq!(full_quota["truncated"], true);
    assert_eq!(full_quota["data"]["artifact"], Value::Null);
    assert_eq!(full_quota["data"]["reason"], "limit_exceeded");
    let (status, failed) = call(
        &ah,
        "catalog.describe",
        &rid(),
        json!({"commandId": "no.such"}),
    )
    .await;
    assert!(status >= 400, "{failed}");
    assert_eq!(failed["status"], "failed");
    assert!(failed["error"]["code"].is_string());
    assert_eq!(failed["truncated"], false);

    // A01: the agent `command` tool reaches the same handlers.
    let calls = json!([
        {"commandId": "artifact.put", "contractVersion": 1, "arguments": {"content": "tool evidence\n", "encoding": "utf8", "mimeType": "text/plain"}},
        {"commandId": "artifact.list", "contractVersion": 1, "arguments": {}},
        {"commandId": "artifact.get", "contractVersion": 1, "arguments": {"artifactId": hello_id}},
        {"commandId": "catalog.list", "contractVersion": 1, "arguments": {"availableOnly": false}},
    ])
    .to_string();
    let alpha_c5 = add_conversation(&http, &alpha, "alpha tool").await;
    let t = admit(&http, &alpha, &alpha_c5, &calls).await;
    assert_eq!(wait_run(&http, &t.run).await["state"], "completed");
    let results = tool_results(&llm, &calls);
    ev.record("A01.tool", "tool", json!(results));
    assert_eq!(results.len(), 4, "{results:?}");
    assert_eq!(results[0]["status"], "succeeded", "{}", results[0]);
    assert_eq!(results[0]["data"]["sha256"], sha(b"tool evidence\n"));
    assert_eq!(results[0]["data"]["taskId"], t.id);
    let tool_id = results[0]["data"]["artifactId"].as_str().unwrap();
    let listed: Vec<&str> = results[1]["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["artifactId"].as_str().unwrap())
        .collect();
    assert_eq!(listed, vec![tool_id]);
    assert_error(&results[2], "not_found");
    assert_eq!(results[3]["truncated"], true, "{}", results[3]);
    assert!(results[3]["data"]["artifact"]["artifactId"].is_string());
    for result in &results {
        assert!(
            result.to_string().len() < INLINE_MAX * 2,
            "tool output is bounded"
        );
    }

    // Criterion 4: plant crash residue while the server is stopped.
    let committed_rid: String =
        sqlx::query_scalar("SELECT request_id FROM command_invocations WHERE invocation_id = ?")
            .bind(first["invocationId"].as_str().unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    server.stop().await;
    let tmp = tmp_dir(home);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("interrupted.tmp"), b"partial bytes").unwrap();
    let orphan = "bytes renamed into place before the metadata commit\n";
    let orphan_blob = blob_path(home, &sha(orphan.as_bytes()));
    std::fs::create_dir_all(orphan_blob.parent().unwrap()).unwrap();
    std::fs::write(&orphan_blob, orphan).unwrap();
    let orphan_rid = rid();
    let orphan_args = json!({"content": orphan, "encoding": "utf8", "mimeType": "text/plain"});
    let digest = CommandRequest {
        protocol_version: 1,
        command_id: "artifact.put".to_owned(),
        contract_version: 1,
        request_id: orphan_rid.clone(),
        arguments: orphan_args.clone(),
        task_id: Some(a.id.clone()),
    }
    .payload_digest();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO command_invocations (task_id, request_id, invocation_id, command_id, \
         contract_version, payload_digest, principal, state, created_at) \
         VALUES (?, ?, ?, 'artifact.put', 1, ?, 'task', 'admitted', ?)",
    )
    .bind(&a.id)
    .bind(&orphan_rid)
    .bind(rid())
    .bind(&digest)
    .bind(&now)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE command_invocations SET state = 'admitted', result = NULL, settled_at = NULL \
         WHERE task_id = ? AND request_id = ?",
    )
    .bind(&a.id)
    .bind(&committed_rid)
    .execute(&db)
    .await
    .unwrap();
    let past = "2000-01-01T00:00:00.000Z";
    let expire = |id: String| {
        let db = db.clone();
        async move {
            sqlx::query("UPDATE command_artifacts SET expires_at = ? WHERE id = ?")
                .bind(past)
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
    };
    // hello (A) shares bytes with B's live artifact; bin is unique; the
    // large and secret artifacts carry open Issue and recovery pins.
    for id in [&hello_id, &bin_id, &large_id, &secret_id] {
        expire(id.clone()).await;
    }
    for (id, kind, reference) in [
        (&large_id, "issue", "issue-42"),
        (&secret_id, "recovery", "execution-7"),
    ] {
        sqlx::query(
            "INSERT INTO command_artifact_pins (artifact_id, kind, reference, created_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(kind)
        .bind(reference)
        .bind(&now)
        .execute(&db)
        .await
        .unwrap();
    }
    let before: BTreeSet<String> = files(&home.join("command-artifacts"))
        .iter()
        .map(|p| p.strip_prefix(home).unwrap().display().to_string())
        .collect();
    let config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let _server = start_server(home, config).await;
    let after_files: BTreeSet<String> = files(&home.join("command-artifacts"))
        .iter()
        .map(|p| p.strip_prefix(home).unwrap().display().to_string())
        .collect();
    ev.record(
        "C4.sweep",
        "fs",
        json!({"before": before, "after": after_files}),
    );
    assert!(files(&tmp).is_empty(), "temporary files swept");
    assert!(!orphan_blob.exists(), "unreferenced blob swept");
    assert!(
        blob_path(home, &sha(hello.as_bytes())).exists(),
        "shared bytes kept for B"
    );
    assert!(
        !blob_path(home, &sha(&binary)).exists(),
        "expired bytes swept"
    );
    assert!(
        blob_path(home, large_put["data"]["sha256"].as_str().unwrap()).exists(),
        "issue pin kept"
    );
    assert!(
        blob_path(home, secret_put["data"]["sha256"].as_str().unwrap()).exists(),
        "recovery pin kept"
    );
    assert!(blob_path(home, &sha(b"second\n")).exists());

    let (status, expired) = get(&ah, &bin_id, json!({})).await;
    assert_eq!(status, 404, "{expired}");
    assert_error(&expired, "expired");
    let (status, hidden) = get(&bh, &bin_id, json!({})).await;
    assert_eq!(status, 404, "{hidden}");
    assert_error(&hidden, "not_found");
    let (status, shared) = get(&bh, &b_hello_id, json!({})).await;
    assert_eq!(status, 200, "{shared}");
    assert_eq!(shared["data"]["content"], hello);
    let (status, own_expired) = get(&ah, &hello_id, json!({})).await;
    assert_eq!(status, 404, "{own_expired}");
    assert_error(&own_expired, "expired");
    assert_eq!(read_all(&ah, &large_id).await, large.as_bytes());
    assert_eq!(
        sha(&read_all(&ah, &secret_id).await),
        secret_put["data"]["sha256"]
    );

    let (status, lost) = ah
        .get(&format!("/api/commands/v1/receipts/{orphan_rid}"))
        .await;
    ev.record(
        "C4.interrupted-put",
        "http",
        json!({"status": status, "body": lost}),
    );
    assert_eq!(lost["status"], "failed", "{lost}");
    assert_eq!(lost["error"]["details"]["stored"], false, "{lost}");
    let (_, retried) = call(&ah, "artifact.put", &orphan_rid, orphan_args).await;
    assert_eq!(retried["replayed"], true, "{retried}");
    assert_eq!(retried["status"], "failed");
    let recovered = put_text(&ah, orphan).await;
    assert_eq!(recovered["data"]["sha256"], sha(orphan.as_bytes()));
    assert!(orphan_blob.exists());
    let (status, settled) = ah
        .get(&format!("/api/commands/v1/receipts/{committed_rid}"))
        .await;
    ev.record(
        "C4.committed-put",
        "http",
        json!({"status": status, "body": settled}),
    );
    assert_eq!(status, 200, "{settled}");
    assert_eq!(settled["status"], "succeeded");
    assert_eq!(settled["data"]["artifactId"], second_id);
    assert_eq!(settled["data"]["sha256"], sha(b"second\n"));

    // Secrets in fields other than content never persist either.
    for (field, arguments) in [
        (
            "encoding",
            json!({"content": "x", "encoding": PROVIDER_KEY, "mimeType": "text/plain"}),
        ),
        (
            "displayName",
            json!({"content": "x", "encoding": "utf8", "mimeType": "text/plain", "displayName": PROVIDER_KEY}),
        ),
        (
            "mimeType",
            json!({"content": "x", "encoding": "utf8", "mimeType": format!("text/{PROVIDER_KEY}")}),
        ),
    ] {
        let (status, refused) = call(&ah, "artifact.put", &rid(), arguments).await;
        ev.record(
            &format!("C2.secret-{field}"),
            "http",
            json!({"status": status, "body": refused}),
        );
        assert!(!refused.to_string().contains(PROVIDER_KEY), "{field}");
        if status == 200 {
            assert_eq!(refused["data"]["redacted"], true, "{field}: {refused}");
        }
    }

    // Criterion 2: no canary anywhere in the runtime home or evidence.
    let found = leaks(home, &canaries);
    assert!(found.is_empty(), "secrets persisted: {found:?}");

    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&scrub(&e.to_string(), &canaries)).unwrap())
        .collect();
    let catalog = rushdino_common::commands::Catalog::compiled();
    let manifest = json!({
        "scenario": "H07 immutable bounded execution artifacts (A10, A21)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backends": {"process_supervisor": "sandbox_unavailable", "script_worker": "sandbox_unavailable"},
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "catalogHash": catalog.hash(),
        "catalogVersion": catalog.catalog_version,
        "limits": {"artifactMaxBytes": ARTIFACT_MAX, "taskArtifactMaxBytes": TASK_MAX, "inlineResultMaxBytes": INLINE_MAX, "rangeMaxBytes": RANGE_MAX},
        "runtimeHome": "disposable tempdir, removed after the test",
        "crashResidue": "planted while stopped: temp file, orphan blob with admitted put receipt, committed put without receipt, expired and pinned artifacts",
        "events": events.len(),
    });
    let digests = json!({
        "hello": sha(hello.as_bytes()),
        "binary": sha(&binary),
        "large": large_put["data"]["sha256"],
        "secretRedacted": secret_put["data"]["sha256"],
        "spill": spilled["data"]["artifact"]["sha256"],
        "orphan": sha(orphan.as_bytes()),
        "storeBefore": before,
        "storeAfter": after_files,
    });
    let dir = support::write_evidence(
        "artifacts",
        &manifest,
        &events,
        "cargo test -p rushdino-cli --test artifacts -- --nocapture\n",
        &[(
            "digests.json",
            serde_json::to_string_pretty(&digests).unwrap() + "\n",
        )],
    );
    let found = leaks(&dir, &canaries);
    assert!(found.is_empty(), "secrets in evidence: {found:?}");
    eprintln!("evidence: {}", dir.display());
}
