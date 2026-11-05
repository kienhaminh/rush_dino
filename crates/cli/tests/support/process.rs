//! Process-command helpers shared by the contained-process scenarios.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use rushdino_common::AppConfig;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Http, write_home};

pub const OUTPUT_MAX: u64 = 256 * 1024;
pub const TERMINAL: [&str; 5] = ["succeeded", "failed", "expired", "cancelled", "unknown"];

pub fn rid() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn envelope(command: &str, request_id: &str, arguments: Value) -> Value {
    json!({
        "protocolVersion": 1,
        "commandId": command,
        "contractVersion": 1,
        "requestId": request_id,
        "arguments": arguments,
    })
}

pub async fn call(http: &Http, command: &str, request_id: &str, arguments: Value) -> (u16, Value) {
    http.post(
        "/api/commands/v1/invoke",
        &envelope(command, request_id, arguments),
    )
    .await
}

pub struct Task {
    pub id: String,
    pub run: String,
    pub token: String,
}

impl Task {
    pub fn http(&self, port: u16) -> Http {
        Http::task(port, &self.token)
    }
}

/// A project whose single folder is `path`; returns project and workspace IDs.
pub async fn create_project(http: &Http, name: &str, path: &Path) -> (String, String) {
    let (status, project) = http
        .post(
            "/api/projects",
            &json!({"name": name, "path": path.to_str().unwrap()}),
        )
        .await;
    assert!(status == 200 || status == 201, "{project}");
    let id = project["id"].as_str().expect("project id").to_owned();
    let (status, detail) = http.get(&format!("/api/projects/{id}")).await;
    assert_eq!(status, 200, "{detail}");
    let workspace = detail["project"]["folders"][0]["id"]
        .as_str()
        .expect("folder id")
        .to_owned();
    (id, workspace)
}

pub async fn admit(http: &Http, project: &str, objective: &str) -> Task {
    admit_with(http, project, objective, None).await
}

/// Operator admission with optional `limits`.
pub async fn admit_with(
    http: &Http,
    project: &str,
    objective: &str,
    limits: Option<Value>,
) -> Task {
    let mut arguments = json!({
        "projectId": project,
        "conversationId": "desktop",
        "objective": objective,
        "mode": "reasoning",
    });
    if let Some(limits) = limits {
        arguments["limits"] = limits;
    }
    let (status, admitted) = http
        .post(
            "/api/commands/v1/tasks",
            &json!({
                "protocolVersion": 1,
                "commandId": "exec.task",
                "contractVersion": 1,
                "requestId": rid(),
                "arguments": arguments,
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

/// Operator admission with `checks` and optional `limits`; returns the
/// status and envelope unchanged.
pub async fn admit_checks(
    http: &Http,
    project: &str,
    checks: Value,
    limits: Option<Value>,
) -> (u16, Value) {
    let mut arguments = json!({
        "projectId": project,
        "conversationId": "desktop",
        "objective": "idle",
        "mode": "reasoning",
        "checks": checks,
    });
    if let Some(limits) = limits {
        arguments["limits"] = limits;
    }
    http.post(
        "/api/commands/v1/tasks",
        &json!({
            "protocolVersion": 1,
            "commandId": "exec.task",
            "contractVersion": 1,
            "requestId": rid(),
            "arguments": arguments,
        }),
    )
    .await
}

pub async fn wait_run(http: &Http, run_id: &str) -> Value {
    let (status, run) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{run}");
    run
}

pub async fn launch(http: &Http, request_id: &str, arguments: Value) -> (u16, Value) {
    call(http, "exec.process", request_id, arguments).await
}

pub async fn get_exec(http: &Http, id: &str, extra: Value) -> (u16, Value) {
    let mut arguments = json!({"executionId": id});
    for (k, v) in extra.as_object().unwrap() {
        arguments[k] = v.clone();
    }
    call(http, "execution.get", &rid(), arguments).await
}

pub async fn wait_exec(http: &Http, id: &str, extra: Value) -> (u16, Value) {
    let mut arguments = json!({"executionId": id});
    for (k, v) in extra.as_object().unwrap() {
        arguments[k] = v.clone();
    }
    call(http, "execution.wait", &rid(), arguments).await
}

/// Long-polls until the execution is terminal.
pub async fn settle(http: &Http, id: &str) -> Value {
    let started = Instant::now();
    let mut cursor = 0i64;
    loop {
        let (status, waited) =
            wait_exec(http, id, json!({"cursor": cursor, "timeoutMs": 5000})).await;
        assert_eq!(status, 200, "{waited}");
        let data = &waited["data"];
        if TERMINAL.contains(&data["state"].as_str().unwrap()) {
            return waited;
        }
        cursor = data["cursor"].as_i64().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "execution {id} never settled: {waited}"
        );
    }
}

/// Long-polls the task until its verification settles.
pub async fn verification_settled(http: &Http, task: &str) -> Value {
    let started = Instant::now();
    let mut cursor = 0i64;
    loop {
        let (status, waited) = call(
            http,
            "execution.wait",
            &rid(),
            json!({"executionId": task, "cursor": cursor, "timeoutMs": 5000}),
        )
        .await;
        assert_eq!(status, 200, "{waited}");
        let data = waited["data"].clone();
        if data["state"] != "verifying" && data["verification"]["state"] != "running" {
            return data;
        }
        cursor = data["cursor"].as_i64().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "verification of {task} never settled: {data}"
        );
    }
}

pub fn content(stream: &Value) -> Vec<u8> {
    match stream["contentEncoding"].as_str().unwrap_or("utf8") {
        "base64" => STANDARD
            .decode(stream["content"].as_str().unwrap_or_default())
            .unwrap(),
        _ => stream["content"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec(),
    }
}

/// Reads one stream to its end through bounded pages, checking that every
/// cursor moves forward by exactly the bytes returned.
pub async fn read_stream(http: &Http, id: &str, stream: &str) -> Vec<u8> {
    let key = format!("{stream}Offset");
    let mut offset = 0u64;
    let mut bytes = Vec::new();
    loop {
        let (status, page) =
            get_exec(http, id, json!({key.clone(): offset, "maxBytes": 4096})).await;
        assert_eq!(status, 200, "{page}");
        let out = &page["data"]["output"][stream];
        assert_eq!(out["offset"], offset, "{page}");
        let chunk = content(out);
        assert!(chunk.len() <= 4096, "page bounded");
        let next = out["nextOffset"].as_u64().unwrap();
        assert_eq!(next, offset + chunk.len() as u64, "cursor moves by bytes");
        bytes.extend_from_slice(&chunk);
        if chunk.is_empty() {
            return bytes;
        }
        offset = next;
    }
}

pub fn sh(script: &str) -> Value {
    json!(["/bin/sh", "-c", script])
}

/// Every `prepare` record the Supervisors journaled under this home.
pub fn prepares(home: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(home.join("sv")) else {
        return out;
    };
    for dir in dirs.flatten() {
        let Ok(journal) = std::fs::read_to_string(dir.path().join("journal.jsonl")) else {
            continue;
        };
        for line in journal.lines() {
            let entry: Value = serde_json::from_str(line).unwrap_or_default();
            if entry["r"]["kind"] == "prepare" {
                out.push(entry["r"].clone());
            }
        }
    }
    out
}

pub fn supervisor_dirs(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join("sv"))
        .map(|dirs| dirs.flatten().map(|d| d.path()).collect())
        .unwrap_or_default()
}

/// Supervisor processes serving this home, by `ps`.
pub fn supervisor_pids(home: &Path) -> Vec<String> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,args="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("rushdino-supervisor") && l.contains(home.to_str().unwrap()))
        .map(|l| l.trim().split(' ').next().unwrap_or_default().to_owned())
        .collect()
}

pub fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

pub fn scrub(text: &str, canaries: &[&str]) -> String {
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

pub fn digest_tree(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap().display().to_string();
                if rel.starts_with("bin/") {
                    continue;
                }
                out.insert(rel, sha(&std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    out
}

pub fn tool(name: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("/usr/bin/xcrun")
        .args(["--find", name])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

pub fn sdk_path() -> String {
    let out = std::process::Command::new("/usr/bin/xcrun")
        .arg("--show-sdk-path")
        .output()
        .expect("xcrun");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

pub fn developer_dir() -> PathBuf {
    let out = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .expect("xcode-select");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
        .canonicalize()
        .unwrap()
}

pub fn supervisor_binary() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_rushdino")).with_file_name("rushdino-supervisor");
    assert!(
        path.exists(),
        "{} is missing; run `cargo build -p rushdino-supervisor` or `cargo test --workspace`",
        path.display()
    );
    path
}

pub fn configure(
    home: &Path,
    port: u16,
    llm: &str,
    secret: &str,
    enabled: bool,
    helper: &Path,
    read_roots: Vec<PathBuf>,
) -> AppConfig {
    let mut config = write_home(home, port, secret, Some(llm));
    config.commands.process.enabled = enabled;
    config.commands.process.supervisor_path = Some(helper.to_path_buf());
    config.commands.process.read_roots = read_roots;
    config.commands.process.output_max_bytes = OUTPUT_MAX;
    config.commands.process.supervisor_idle_exit_secs = 3;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    config
}

/// The basic bash tool's catalog CLI invocation, preserving structured inputs.
pub fn catalog_tool(command: &str, request_id: &str, arguments: Value) -> Value {
    let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    json!({"tool":"bash", "arguments":{"command":format!(
        "rushdino {} --args-json {} --request-id {} --json",
        command.replace('.', " "), quote(&arguments.to_string()), quote(request_id)
    )}})
}

pub fn catalog_tool_result(output: &str) -> Value {
    let (_, rest) = output
        .split_once("\nstdout:\n")
        .unwrap_or_else(|| panic!("not a bash result: {output}"));
    let (stdout, _) = rest
        .rsplit_once("\nstderr:\n")
        .expect("bash stderr section");
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|error| panic!("CLI envelope: {error}: {stdout}"))
}
