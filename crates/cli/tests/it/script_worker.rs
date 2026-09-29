//! H13: composed `exec.script` in a fresh bounded worker (A03, A09, A10,
//! A11). Production `build_app_with_state`, real migrations and listeners,
//! the real `rushdino` and `rushdino-supervisor` binaries, actual Seatbelt
//! domains, HMAC and task credentials, the in-domain task channel and a
//! recorded LLM at the HTTP seam. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/script_worker/`.
//!
//! Failure modes this guards:
//! - a script needs a reasoning turn per child call, or a child call skips
//!   admission, grants, approval gates or the observation bound;
//! - JS state leaks between invocations; the worker sees files, network,
//!   environment, modules, provider credentials or a mutable context;
//! - a script starts `exec.script` or `exec.task` from inside a domain;
//! - a child failure the script catches disappears from the outcome, or a
//!   failed check is reported as a successful script child;
//! - a failure after a file effect rolls it back or hides it; resubmitting
//!   the script request reruns the worker; a script retry repeats an effect
//!   instead of replaying its receipt, or accepts a changed payload;
//! - source, memory, CPU, output or call limits are not enforced, a worker
//!   crash or runaway loop disturbs Axum, or an unresolvable promise or a
//!   pending host call outlives the script deadline;
//! - a session launched by a script is stopped or disowned when the script
//!   returns, or script completion changes the task's own state;
//! - the worker takes one of the task's process slots;
//! - a domain holds unbounded channel connections, or a connection that
//!   never sends its request keeps server resources forever;
//! - a `rushdino` CLI inside a domain needs or honours an environment token,
//!   reaches operator admission, approval resolution, another task or a
//!   legacy route;
//! - credentials appear in evidence.
use crate::support;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use support::{
    assert_error, free_port, head_commit,
    process::{
        admit, call, configure, create_project, developer_dir, get_exec, launch, prepares, rid,
        scrub, sdk_path, settle, sh, sha, supervisor_binary, tool, wait_run,
    },
    start_isolated_server, Evidence, Http, PROVIDER_KEY,
};

const SECRET: &str = "h13-operator-secret-7a41";

const CALC_C: &str = "#include <stdio.h>\n\
int add(int a, int b) {\n    return a - b;\n}\n\
int main(void) {\n    int got = add(2, 3);\n    printf(\"add(2,3)=%d\\n\", got);\n    return got == 5 ? 0 : 1;\n}\n";

const CHECK_SH: &str =
    "set -e\nmkdir -p out\n\"$CC\" -isysroot \"$SDKROOT\" -o out/calc calc.c\n./out/calc\n";

/// Finds the sources, runs the check, reads its failure, patches the
/// defect and runs the check again; every step is a host call.
const FIX_JS: &str = r#"
const ws = input.workspaceId;
const TERMINAL = ["succeeded", "failed", "expired", "cancelled", "unknown"];
const settle = async (id) => {
  let cursor = 0;
  for (;;) {
    const w = await rd.call("execution.wait", {executionId: id, cursor, timeoutMs: 10000});
    if (w.status === "failed" || TERMINAL.includes(w.data.state)) return w;
    cursor = w.data.cursor;
  }
};
const check = async () => {
  const run = await rd.call("exec.process", {workspaceId: ws, argv: ["/bin/sh", "check.sh"], env: input.env, timeoutMs: 60000, mode: "oneshot"});
  if (run.status !== "accepted") return {state: "not_launched", error: run.error};
  const done = await settle(run.executionId);
  return {executionId: run.executionId, state: done.data.state, exit: done.data.exit,
    stdout: done.data.output.stdout.content, stderr: done.data.output.stderr.content.slice(-300)};
};
const found = await rd.call("files.find", {workspaceId: ws, pattern: "*.c"});
const before = await check();
rd.emit({phase: "before", state: before.state, stdout: before.stdout, stderr: before.stderr});
const src = await rd.call("files.read", {workspaceId: ws, path: "calc.c"});
const edit = await rd.call("files.patch", {workspaceId: ws, path: "calc.c", expectedDigest: src.data.digest,
  replacements: [{oldText: "return a - b;", newText: "return a + b;", replaceAll: false}]});
const after = await check();
rd.emit({phase: "after", state: after.state, stdout: after.stdout, stderr: after.stderr});
return {files: found.data.entries.map(e => e.path), edit: edit.status, before: before.state, after: after.state};
"#;

const CHECKS: &str = "A03 one agent tool call runs find/read/patch/check twice in one worker; 2 model turns for every child call\n\
A03 source and input are immutable task artifacts; another task cannot read them or start from them\n\
A03 fresh JS state, no ambient globals or modules, frozen context and input, worker env HOME/PATH/TMPDIR only\n\
A03 nested exec.script and exec.task are refused at the channel and stay visible as failed children\n\
A09 a caught failed child stays in failedChildren with its receipt\n\
A10 source, envelope and limit bounds refuse before launch; CPU, memory, output and call limits end the worker explicitly\n\
A10 Axum serves during a runaway script; an unresolvable promise stalls, a pending host call expires at the deadline, a killed worker is crashed\n\
A11 an effect before a throw survives; resubmitting the request replays without a second worker; a child retry by requestId replays, a blind retry conflicts\n\
A03 a session started by a script stays owned and usable after return; the worker holds no process slot\n\
A03 script completion leaves the task state unchanged\n\
channel a domain holds at most 8 connections and an idle one closes after 10 s\n\
channel the in-domain CLI acts only as its task; env tokens, admission, nesting, approval resolution, other tasks and legacy routes are refused\n";

/// Dials the task channel 20 times and holds every connection without
/// sending; reports how many the server keeps open, then again after the
/// first-request timeout.
const FLOOD_C: &str = r#"
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
static int dial(void) {
  char b = 'd', c;
  if (write(3, &b, 1) != 1) return -1;
  struct iovec iov = {&c, 1};
  union { struct cmsghdr h; char buf[CMSG_SPACE(sizeof(int))]; } u;
  struct msghdr m;
  memset(&m, 0, sizeof m);
  m.msg_iov = &iov; m.msg_iovlen = 1; m.msg_control = u.buf; m.msg_controllen = sizeof u.buf;
  if (recvmsg(3, &m, 0) != 1) return -1;
  struct cmsghdr *h = CMSG_FIRSTHDR(&m);
  if (!h) return -1;
  int fd;
  memcpy(&fd, CMSG_DATA(h), sizeof fd);
  return fd;
}
static int open_count(int *fds) {
  int n = 0;
  for (int i = 0; i < 20; i++) {
    if (fds[i] < 0) continue;
    struct pollfd p = {fds[i], POLLIN, 0};
    char c;
    if (poll(&p, 1, 0) <= 0 || recv(fds[i], &c, 1, MSG_PEEK) != 0) n++;
  }
  return n;
}
int main(void) {
  int fds[20];
  for (int i = 0; i < 20; i++) fds[i] = dial();
  usleep(500000);
  int held = open_count(fds);
  sleep(12);
  int dialed = 0;
  for (int i = 0; i < 20; i++) dialed += fds[i] >= 0;
  fprintf(stderr, "dialed=%d fds:", dialed);
  for (int i = 0; i < 20; i++) fprintf(stderr, " %d", fds[i]);
  fprintf(stderr, "\n");
  printf("{\"held\":%d,\"afterTimeout\":%d}\n", held, open_count(fds));
  return 0;
}
"#;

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

/// The objective is a JSON list of `{"tool", "arguments"}` calls made in
/// order; anything else answers in plain text.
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
            "function": {"name": call["tool"], "arguments": call["arguments"].to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Model requests made for `objective` and the tool results it saw last.
fn model_turns(llm: &Llm, objective: &str) -> (usize, Vec<String>) {
    let requests = llm.requests.lock().unwrap();
    let mine: Vec<&Value> = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .is_some_and(|m| {
                        m["role"] == "user"
                            && m["content"]
                                .as_str()
                                .is_some_and(|c| objective_of(c) == objective)
                    })
            })
        })
        .collect();
    let last = mine
        .iter()
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {objective}"));
    let messages = last["messages"].as_array().unwrap();
    let start = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap();
    let results = messages[start..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect();
    (mine.len(), results)
}

async fn script(http: &Http, request_id: &str, arguments: Value) -> (u16, Value) {
    call(http, "exec.script", request_id, arguments).await
}

/// Starts `source` and waits for its execution to settle.
async fn run_script(http: &Http, source: &str, input: Value, limits: Option<Value>) -> Value {
    let mut arguments = json!({"source": source, "input": input});
    if let Some(limits) = limits {
        arguments["limits"] = limits;
    }
    let (status, started) = script(http, &rid(), arguments).await;
    assert_eq!(status, 202, "{started}");
    settle(http, started["executionId"].as_str().unwrap()).await
}

fn outcome(done: &Value) -> &Value {
    &done["data"]["script"]
}

fn children_of<'a>(done: &'a Value, command: &str) -> Vec<&'a Value> {
    outcome(done)["children"]
        .as_array()
        .expect("children")
        .iter()
        .filter(|c| c["commandId"] == command)
        .collect()
}

async fn task_state(db: &SqlitePool, task: &str) -> String {
    sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
        .bind(task)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn healthy(port: u16) -> bool {
    reqwest::get(format!("http://127.0.0.1:{port}/healthz"))
        .await
        .is_ok_and(|r| r.status().is_success())
}

/// PIDs of script workers serving `domain`, by `ps`.
fn worker_pids(domain: &str) -> Vec<i32> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,args="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("rushdino-supervisor script") && l.contains(domain))
        .filter_map(|l| l.trim().split(' ').next()?.parse().ok())
        .collect()
}

fn fixture(project: &Path) {
    std::fs::write(project.join("calc.c"), CALC_C).unwrap();
    std::fs::write(project.join("check.sh"), CHECK_SH).unwrap();
    std::fs::write(project.join("big.js"), "x".repeat(70 * 1024)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)]
async fn scripts_compose_commands_in_a_fresh_bounded_worker() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = support::serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(llm.clone()),
    )
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(project.join("bin")).unwrap();
    let project = project.canonicalize().unwrap();
    fixture(&project);
    let initial_calc = sha(CALC_C.as_bytes());
    let helper = supervisor_binary();
    let helper_sha = sha(&std::fs::read(&helper).unwrap());
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let port = free_port();
    let read_roots: Vec<PathBuf> = if macos { vec![developer_dir()] } else { vec![] };
    let config = configure(
        &home,
        port,
        &llm_base,
        SECRET,
        true,
        &helper,
        read_roots.clone(),
    );
    let server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws) = create_project(&http, "alpha", &project).await;
    let beta_dir = root.join("beta");
    std::fs::create_dir_all(&beta_dir).unwrap();
    let (beta, _) = create_project(&http, "beta", &beta_dir).await;
    let mut tokens: Vec<String> = Vec::new();
    let fresh = |_title: &'static str| {
        let http = &http;
        let alpha = alpha.clone();
        async move {
            let task = admit(http, &alpha, "idle").await;
            assert_eq!(wait_run(http, &task.run).await["state"], "completed");
            task
        }
    };
    let other = admit(&http, &beta, "idle").await;
    wait_run(&http, &other.run).await;
    tokens.push(other.token.clone());

    if !macos {
        let t = fresh("unsupported").await;
        let (status, refused) = script(
            &t.http(port),
            &rid(),
            json!({"source": "return 1;", "input": {}}),
        )
        .await;
        assert_eq!(status, 503, "{refused}");
        assert_error(&refused, "sandbox_unavailable");
        server.stop().await;
        support::write_evidence(
            "script_worker",
            &json!({
                "scenario": "H13 composed script worker (A03, A09, A10, A11)",
                "commit": head_commit(),
                "os": std::env::consts::OS,
                "result": "sandbox_unavailable on an unsupported host",
            }),
            &ev.events,
            "cargo test -p rushdino-cli --test it script_worker::\n",
            &[],
        );
        return;
    }
    let sdk = sdk_path();
    let clang = tool("clang").expect("clang");
    let env = json!({"SDKROOT": sdk, "CC": clang, "LANG": "C"});

    // --- A03: one agent tool call composes the whole fix; no reasoning turn per child.
    let objective = json!([
        {"tool": "command", "arguments": {"commandId": "exec.script", "contractVersion": 1,
            "requestId": "agent-fix-1",
            "arguments": {"source": FIX_JS, "input": {"workspaceId": ws, "env": env}}}},
    ])
    .to_string();
    let fix = admit(&http, &alpha, &objective).await;
    tokens.push(fix.token.clone());
    assert_eq!(wait_run(&http, &fix.run).await["state"], "completed");
    let (turns, results) = model_turns(&llm, &objective);
    let accepted: Value = serde_json::from_str(&results[0]).expect("tool envelope");
    ev.record("A03.agent-call", "agent", accepted.clone());
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    assert_eq!(accepted["data"]["kind"], "script", "{accepted}");
    let script_id = accepted["executionId"].as_str().unwrap().to_owned();
    let fh = fix.http(port);
    let state_before = task_state(&db, &fix.id).await;
    let done = settle(&fh, &script_id).await;
    ev.record("A03.settled", "http", done.clone());
    let out = outcome(&done);
    assert_eq!(done["data"]["kind"], "script", "{done}");
    assert_eq!(done["data"]["state"], "succeeded", "{done}");
    assert_eq!(out["completion"], "returned", "{done}");
    assert_eq!(out["value"]["files"], json!(["calc.c"]), "{done}");
    assert_eq!(out["value"]["before"], "failed", "{done}");
    assert_eq!(out["value"]["after"], "succeeded", "{done}");
    assert_eq!(out["value"]["edit"], "succeeded", "{done}");
    let emitted = out["emitted"].as_array().expect("emitted");
    assert_eq!(emitted.len(), 2, "{done}");
    assert_eq!(emitted[0]["stdout"], "add(2,3)=-1\n");
    assert_eq!(emitted[1]["stdout"], "add(2,3)=5\n");
    let children = out["children"].as_array().unwrap();
    assert!(children.len() >= 7, "{done}");
    assert_eq!(
        turns,
        2,
        "one model turn to call exec.script and one to finish, for {} child calls",
        children.len()
    );
    for child in children {
        assert!(child["invocationId"].is_string(), "{child}");
        assert!(
            child["requestId"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{script_id}:")),
            "{child}"
        );
    }
    let checks = children_of(&done, "exec.process");
    assert_eq!(checks.len(), 2, "{done}");
    assert_eq!(checks[0]["executionState"], "failed", "{done}");
    assert_eq!(checks[1]["executionState"], "succeeded", "{done}");
    assert_eq!(
        out["failedChildren"], 1,
        "the failed first check stays visible: {done}"
    );
    let patched = std::fs::read_to_string(project.join("calc.c")).unwrap();
    assert!(patched.contains("return a + b;"), "{patched}");
    let final_calc = sha(patched.as_bytes());
    let source_ref = &accepted["data"]["source"];
    assert_eq!(source_ref["sha256"], sha(FIX_JS.as_bytes()));
    let (status, source_back) = call(
        &fh,
        "artifact.get",
        &rid(),
        json!({"artifactId": source_ref["artifactId"]}),
    )
    .await;
    assert_eq!(status, 200, "{source_back}");
    assert_eq!(source_back["data"]["content"], FIX_JS);
    assert!(accepted["data"]["input"]["artifactId"].is_string());
    let (status, cross) = call(
        &other.http(port),
        "artifact.get",
        &rid(),
        json!({"artifactId": source_ref["artifactId"]}),
    )
    .await;
    assert_eq!(status, 404, "another task cannot read the source: {cross}");
    let state_after = task_state(&db, &fix.id).await;
    ev.record(
        "A03.task-state",
        "db",
        json!({"before": state_before, "after": state_after}),
    );
    assert_eq!(
        state_before, state_after,
        "script completion is not task success"
    );
    assert_ne!(state_after, "succeeded");

    // --- A09: a caught failed child stays in the mandatory outcome.
    let t = fresh("caught").await;
    let th = t.http(port);
    tokens.push(t.token.clone());
    let caught_js = r#"
const r = await rd.call("files.patch", {workspaceId: input.ws, path: "calc.c", expectedDigest: "0".repeat(64),
  replacements: [{oldText: "a + b", newText: "a * b", replaceAll: false}]});
let caught = false;
try { if (r.status === "failed") throw new Error(r.error.code); } catch (e) { caught = true; }
rd.emit({caught});
return {ok: true};
"#;
    let caught = run_script(&th, caught_js, json!({"ws": ws}), None).await;
    ev.record("A09.caught", "http", caught.clone());
    assert_eq!(caught["data"]["state"], "succeeded", "{caught}");
    assert_eq!(outcome(&caught)["value"], json!({"ok": true}));
    assert_eq!(outcome(&caught)["failedChildren"], 1, "{caught}");
    let failed = &children_of(&caught, "files.patch")[0];
    assert_eq!(failed["status"], "failed", "{caught}");
    assert_eq!(failed["errorCode"], "content_conflict", "{caught}");
    let (status, receipt) = http
        .get(&format!(
            "/api/commands/v1/receipts/{}?taskId={}",
            failed["requestId"].as_str().unwrap(),
            t.id
        ))
        .await;
    assert_eq!(status, 409, "{receipt}");
    assert_eq!(receipt["invocationId"], failed["invocationId"]);
    assert_error(&receipt, "content_conflict");
    assert_eq!(
        sha(&std::fs::read(project.join("calc.c")).unwrap()),
        final_calc
    );

    // --- Fresh state, no ambient authority, no nested executions.
    let leak = run_script(
        &th,
        "globalThis.leak = 42; return typeof leak;",
        json!({}),
        None,
    )
    .await;
    assert_eq!(outcome(&leak)["value"], "number");
    let probe_js = r#"
const probes = {};
for (const name of ["leak", "require", "process", "std", "os", "fetch", "XMLHttpRequest", "setTimeout",
  "Deno", "Bun", "module", "exports", "importScripts", "WebAssembly"]) probes[name] = typeof globalThis[name];
let dynamicImport;
try { await import("os"); dynamicImport = "loaded"; } catch (e) { dynamicImport = "rejected"; }
let contextFrozen;
try { rd.context.taskId = "forged"; contextFrozen = rd.context.taskId !== "forged"; } catch (e) { contextFrozen = true; }
let inputFrozen;
try { input.extra = 1; inputFrozen = input.extra === undefined; } catch (e) { inputFrozen = true; }
const nestedScript = await rd.call("exec.script", {source: "return 1;", input: {}});
const nestedTask = await rd.call("exec.task", {objective: "nested", mode: "reasoning"});
return {probes, dynamicImport, contextFrozen, inputFrozen, context: rd.context,
  nestedScript: nestedScript.error.code, nestedTask: nestedTask.error.code};
"#;
    let probe = run_script(&th, probe_js, json!({"k": [1, 2]}), None).await;
    ev.record("A03.ambient", "http", probe.clone());
    let value = &outcome(&probe)["value"];
    for (name, kind) in value["probes"].as_object().unwrap() {
        assert_eq!(kind, "undefined", "{name} is ambient: {probe}");
    }
    assert_eq!(value["dynamicImport"], "rejected");
    assert_eq!(value["contextFrozen"], true);
    assert_eq!(value["inputFrozen"], true);
    assert_eq!(value["context"]["taskId"], t.id);
    assert_eq!(
        value["context"]["executionId"],
        probe["data"]["executionId"]
    );
    assert_eq!(value["nestedScript"], "capability_denied");
    assert_eq!(value["nestedTask"], "capability_denied");
    assert_eq!(outcome(&probe)["failedChildren"], 2, "{probe}");
    let domain = probe["data"]["receipt"]["domainId"].as_str().unwrap();
    let prepared = prepares(&home)
        .into_iter()
        .find(|p| p["domain"] == domain)
        .expect("worker prepare record");
    ev.record("A03.worker-prepare", "supervisor", prepared.clone());
    assert_eq!(prepared["envNames"], json!(["HOME", "PATH", "TMPDIR"]));
    assert_eq!(prepared["script"], true, "{prepared}");

    // --- A10: source, envelope, argument and limit bounds before launch.
    let (status, big) = script(
        &th,
        &rid(),
        json!({"source": "x".repeat(70 * 1024), "input": {}}),
    )
    .await;
    assert_eq!(status, 413, "{big}");
    assert_error(&big, "payload_too_large");
    let (status, stored) = call(
        &th,
        "files.read",
        &rid(),
        json!({"workspaceId": ws, "path": "big.js", "asArtifact": true}),
    )
    .await;
    assert_eq!(status, 200, "{stored}");
    let big_artifact = stored["data"]["artifact"]["artifactId"].clone();
    let prepared_before = prepares(&home).len();
    let (status, oversized) = script(
        &th,
        &rid(),
        json!({"sourceArtifactId": big_artifact, "input": {}}),
    )
    .await;
    ev.record(
        "A10.source-limit",
        "http",
        json!({"status": status, "body": oversized}),
    );
    assert_eq!(status, 409, "{oversized}");
    assert_error(&oversized, "limit_exceeded");
    assert_eq!(oversized["error"]["details"]["limit"], "source");
    for bad in [
        json!({"source": "return 1;", "sourceArtifactId": big_artifact, "input": {}}),
        json!({"input": {}}),
        json!({"source": "return 1;", "input": {}, "limits": {"cpuMs": 60_000}}),
        json!({"source": "return 1;", "input": {}, "limits": {"memoryBytes": 1 << 30}}),
        json!({"source": "return 1;", "input": {}, "limits": {"unknown": 1}}),
    ] {
        let (status, refused) = script(&th, &rid(), bad.clone()).await;
        assert_eq!(status, 400, "{bad} -> {refused}");
        assert_error(&refused, "invalid_arguments");
    }
    let (status, foreign) = script(
        &other.http(port),
        &rid(),
        json!({"sourceArtifactId": source_ref["artifactId"], "input": {}}),
    )
    .await;
    assert_eq!(status, 404, "{foreign}");
    assert_eq!(prepares(&home).len(), prepared_before, "nothing launched");

    // --- A10: runtime limits end the worker with an explicit outcome while Axum serves.
    let (status, spin) = script(
        &th,
        &rid(),
        json!({"source": "for (;;) {}", "input": {}, "limits": {"cpuMs": 1500}}),
    )
    .await;
    assert_eq!(status, 202, "{spin}");
    let mut health = Vec::new();
    for _ in 0..5 {
        let at = Instant::now();
        health.push((healthy(port).await, at.elapsed().as_millis()));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(health.iter().all(|(ok, _)| *ok), "{health:?}");
    let spin = settle(&th, spin["executionId"].as_str().unwrap()).await;
    ev.record(
        "A10.cpu",
        "http",
        json!({"settled": spin, "healthDuringRun": health}),
    );
    assert_eq!(spin["data"]["state"], "failed", "{spin}");
    assert_eq!(outcome(&spin)["completion"], "limit");
    assert_eq!(outcome(&spin)["reason"], "cpu");
    let cases = [
        (
            "memory",
            "const a = []; for (;;) a.push(new Array(65536).fill(7));",
            json!({"memoryBytes": 16 << 20}),
        ),
        (
            "output",
            "rd.emit(\"y\".repeat(40000)); return 1;",
            json!({}),
        ),
        (
            "output",
            "return \"z\".repeat(40000);",
            json!({"outputBytes": 32 * 1024}),
        ),
        (
            "calls",
            "for (let i = 0; i < 5; i++) await rd.call(\"system.health\", {}); return 1;",
            json!({"maxCalls": 3}),
        ),
    ];
    for (reason, source, limits) in cases {
        let done = run_script(&th, source, json!({}), Some(limits)).await;
        ev.record(&format!("A10.{reason}"), "http", done.clone());
        assert_eq!(done["data"]["state"], "failed", "{done}");
        assert_eq!(outcome(&done)["completion"], "limit", "{done}");
        assert_eq!(outcome(&done)["reason"], reason, "{done}");
        assert!(
            done["data"]["script"].to_string().len() < 40 * 1024,
            "outcome is bounded"
        );
        if reason == "calls" {
            assert_eq!(outcome(&done)["children"].as_array().unwrap().len(), 3);
        }
    }
    let stalled_at = Instant::now();
    let stalled = run_script(
        &th,
        "await new Promise(() => {}); return 1;",
        json!({}),
        None,
    )
    .await;
    ev.record("A10.stalled", "http", stalled.clone());
    assert_eq!(stalled["data"]["state"], "failed", "{stalled}");
    assert_eq!(outcome(&stalled)["completion"], "stalled", "{stalled}");
    assert!(stalled_at.elapsed() < Duration::from_secs(20));

    // A pending host call does not outlive the script deadline; the process it
    // started stays owned by the task.
    let pending_js = r#"
const run = await rd.call("exec.process", {workspaceId: input.ws, argv: ["/bin/sleep", "60"], mode: "oneshot", timeoutMs: 120000});
rd.emit({sleeper: run.executionId});
await rd.call("execution.wait", {executionId: run.executionId, cursor: 1000, timeoutMs: 30000});
return "unreachable";
"#;
    let pending = run_script(
        &th,
        pending_js,
        json!({"ws": ws}),
        Some(json!({"timeoutMs": 3000})),
    )
    .await;
    ev.record("A10.deadline", "http", pending.clone());
    assert_eq!(pending["data"]["state"], "expired", "{pending}");
    assert_eq!(outcome(&pending)["completion"], "expired");
    let sleeper = outcome(&pending)["emitted"][0]["sleeper"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, sleeping) = get_exec(&th, &sleeper, json!({})).await;
    assert_eq!(sleeping["data"]["state"], "running", "{sleeping}");
    let (status, stopped) = call(
        &th,
        "execution.cancel",
        &rid(),
        json!({"executionId": sleeper}),
    )
    .await;
    assert!(status == 200 || status == 202, "{stopped}");
    assert_eq!(settle(&th, &sleeper).await["data"]["state"], "cancelled");

    // A crashed worker leaves Axum and the next script unaffected.
    let (status, doomed) = script(
        &th,
        &rid(),
        json!({"source": "for (;;) {}", "input": {}, "limits": {"cpuMs": 10000}}),
    )
    .await;
    assert_eq!(status, 202, "{doomed}");
    let doomed_id = doomed["executionId"].as_str().unwrap().to_owned();
    let doomed_domain = doomed["data"]["receipt"]["domainId"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = Instant::now();
    let pids = loop {
        let pids = worker_pids(&doomed_domain);
        if !pids.is_empty() || started.elapsed() > Duration::from_secs(5) {
            break pids;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(pids.len(), 1, "one worker process");
    let killed = std::process::Command::new("/bin/kill")
        .args(["-9", &pids[0].to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let crashed = settle(&th, &doomed_id).await;
    ev.record("A10.crash", "http", crashed.clone());
    assert_eq!(crashed["data"]["state"], "failed", "{crashed}");
    assert_eq!(outcome(&crashed)["completion"], "crashed", "{crashed}");
    assert_eq!(crashed["data"]["exit"]["signal"], 9);
    assert!(healthy(port).await);
    let after_crash = run_script(&th, "return 7;", json!({}), None).await;
    assert_eq!(outcome(&after_crash)["value"], 7);

    // --- A11: a failure after a file effect keeps the effect; nothing reruns.
    let effect_rid = rid();
    let effect_js = r#"
const w = await rd.call("files.write", {workspaceId: input.ws, path: "notes.txt", content: "first\n", createOnly: true},
  {requestId: "notes-create"});
rd.emit({wrote: w.status, digest: w.data.newDigest});
throw new Error("boom after the effect");
"#;
    let effect_args = json!({"source": effect_js, "input": {"ws": ws}});
    let (status, effect) = script(&th, &effect_rid, effect_args.clone()).await;
    assert_eq!(status, 202, "{effect}");
    let effect_id = effect["executionId"].as_str().unwrap().to_owned();
    let effect_done = settle(&th, &effect_id).await;
    ev.record("A11.failed-after-effect", "http", effect_done.clone());
    assert_eq!(effect_done["data"]["state"], "failed", "{effect_done}");
    assert_eq!(outcome(&effect_done)["completion"], "threw");
    assert!(outcome(&effect_done)["error"]["message"]
        .as_str()
        .unwrap()
        .contains("boom after the effect"));
    let write = &children_of(&effect_done, "files.write")[0];
    assert_eq!(write["status"], "succeeded", "{effect_done}");
    assert_eq!(write["requestId"], "notes-create");
    assert_eq!(
        std::fs::read_to_string(project.join("notes.txt")).unwrap(),
        "first\n"
    );
    let workers_before = prepares(&home).len();
    let (status, replay) = script(&th, &effect_rid, effect_args).await;
    ev.record(
        "A11.resubmit",
        "http",
        json!({"status": status, "body": replay}),
    );
    assert_eq!(status, 202, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["executionId"], effect_id.as_str());
    assert_eq!(prepares(&home).len(), workers_before, "no second worker");
    let (status, changed) = script(
        &th,
        &effect_rid,
        json!({"source": "return 0;", "input": {}}),
    )
    .await;
    assert_eq!(status, 409, "{changed}");
    assert_error(&changed, "request_conflict");
    let retry_js = r#"
const again = await rd.call("files.write", {workspaceId: input.ws, path: "notes.txt", content: "first\n", createOnly: true},
  {requestId: "notes-create"});
const blind = await rd.call("files.write", {workspaceId: input.ws, path: "notes.txt", content: "first\n", createOnly: true});
const changed = await rd.call("files.write", {workspaceId: input.ws, path: "notes.txt", content: "second\n", createOnly: true},
  {requestId: "notes-create"});
return {againReplayed: again.replayed, againStatus: again.status,
  blind: blind.error && blind.error.code, changed: changed.error && changed.error.code};
"#;
    let retried = run_script(&th, retry_js, json!({"ws": ws}), None).await;
    ev.record("A11.retry", "http", retried.clone());
    assert_eq!(
        outcome(&retried)["value"],
        json!({"againReplayed": true, "againStatus": "succeeded",
            "blind": "content_conflict", "changed": "request_conflict"}),
        "{retried}"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("notes.txt")).unwrap(),
        "first\n"
    );

    // --- Sessions stay owned after the script returns.
    let session_js = r#"
const s = await rd.call("exec.process", {workspaceId: input.ws, argv: ["/bin/cat"], mode: "session", timeoutMs: 120000});
return {executionId: s.executionId, sessionId: s.data.sessionId};
"#;
    let returned = run_script(&th, session_js, json!({"ws": ws}), None).await;
    ev.record("A03.session-return", "http", returned.clone());
    assert_eq!(outcome(&returned)["completion"], "returned");
    let session_exec = outcome(&returned)["value"]["executionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let session_id = outcome(&returned)["value"]["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, alive) = get_exec(&th, &session_exec, json!({})).await;
    assert_eq!(alive["data"]["state"], "running", "{alive}");
    let (status, sent) = call(
        &th,
        "execution.input",
        &rid(),
        json!({"executionId": session_exec, "sessionId": session_id, "data": "ping\n", "closeInput": true}),
    )
    .await;
    assert_eq!(status, 200, "{sent}");
    let echoed = settle(&th, &session_exec).await;
    assert_eq!(echoed["data"]["output"]["stdout"]["content"], "ping\n");
    let (status, foreign) = get_exec(&other.http(port), &session_exec, json!({})).await;
    assert_eq!(status, 404, "{foreign}");

    // The worker holds no process slot: a script can keep two checks running.
    let slots_js = r#"
const a = await rd.call("exec.process", {workspaceId: input.ws, argv: ["/bin/sleep", "30"], mode: "oneshot", timeoutMs: 60000});
const b = await rd.call("exec.process", {workspaceId: input.ws, argv: ["/bin/sleep", "30"], mode: "oneshot", timeoutMs: 60000});
const c = await rd.call("exec.process", {workspaceId: input.ws, argv: ["/bin/sleep", "30"], mode: "oneshot", timeoutMs: 60000});
for (const r of [a, b]) if (r.status === "accepted") await rd.call("execution.cancel", {executionId: r.executionId});
return [a.status, b.status, c.error && c.error.code];
"#;
    let slots = run_script(&th, slots_js, json!({"ws": ws}), None).await;
    ev.record("A03.slots", "http", slots.clone());
    assert_eq!(
        outcome(&slots)["value"],
        json!(["accepted", "accepted", "limit_exceeded"]),
        "{slots}"
    );
    for child in children_of(&slots, "exec.process") {
        if let Some(id) = child["executionId"].as_str() {
            assert_eq!(settle(&th, id).await["data"]["state"], "cancelled");
        }
    }

    // --- A domain holds a bounded number of channel connections, and an idle
    // one is closed once its first request is overdue.
    let flood_src = root.join("flood.c");
    std::fs::write(&flood_src, FLOOD_C).unwrap();
    let built = std::process::Command::new(&clang)
        .args(["-isysroot", &sdk, "-O1", "-o"])
        .arg(project.join("bin/flood"))
        .arg(&flood_src)
        .output()
        .expect("build flood");
    assert!(built.status.success(), "{built:?}");
    std::fs::create_dir_all(project.join("out")).unwrap();
    let (status, flood) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": sh("./bin/flood > out/flood.json"), "mode": "oneshot", "timeoutMs": 60_000}),
    )
    .await;
    assert_eq!(status, 202, "{flood}");
    let flood_done = settle(&th, flood["executionId"].as_str().unwrap()).await;
    assert_eq!(flood_done["data"]["state"], "succeeded", "{flood_done}");
    let flooded: Value = serde_json::from_str(
        std::fs::read_to_string(project.join("out/flood.json"))
            .unwrap()
            .trim(),
    )
    .unwrap();
    ev.record("channel.flood", "process", flooded.clone());
    assert_eq!(
        flooded,
        json!({"held": 8, "afterTimeout": 0}),
        "{}",
        flood_done["data"]["output"]["stderr"]["content"]
    );
    assert!(healthy(port).await);

    // --- The in-domain CLI reaches only its own task, through the channel.
    std::fs::copy(env!("CARGO_BIN_EXE_rushdino"), project.join("bin/rushdino")).unwrap();
    let cli_script = format!(
        "./bin/rushdino files read --workspace-id {ws} --path calc.c > out/read.json 2> out/read.err; echo read=$? > out/codes.txt; \
         RUSHDINO_TASK_TOKEN=rdtask_forgedforgedforgedforgedforgedforged0000 ./bin/rushdino system health > out/forged.json 2>/dev/null; echo forged=$? >> out/codes.txt; \
         ./bin/rushdino exec task --project-id {alpha} --conversation-id x --objective x --mode reasoning > out/admit.json 2>/dev/null; echo admit=$? >> out/codes.txt; \
         ./bin/rushdino exec script --source 'return 1;' > out/nested.json 2>/dev/null; echo nested=$? >> out/codes.txt; \
         ./bin/rushdino approval resolve --approval-id apr_x --expected-version 1 --decision approve > out/resolve.json 2>/dev/null; echo resolve=$? >> out/codes.txt; \
         ./bin/rushdino catalog list --task-id {other} > out/other.json 2>/dev/null; echo other=$? >> out/codes.txt; \
         RUSHDINO_HOME='{home}' ./bin/rushdino kill-switch status --json > out/legacy.json 2>/dev/null; echo legacy=$? >> out/codes.txt",
        other = other.id,
        home = home.display(),
    );
    let (status, inner) = launch(
        &th,
        &rid(),
        json!({"workspaceId": ws, "argv": sh(&cli_script), "mode": "oneshot", "timeoutMs": 60_000}),
    )
    .await;
    assert_eq!(status, 202, "{inner}");
    let inner_done = settle(&th, inner["executionId"].as_str().unwrap()).await;
    assert_eq!(inner_done["data"]["state"], "succeeded", "{inner_done}");
    let read = |name: &str| -> Value {
        serde_json::from_str(
            std::fs::read_to_string(project.join("out").join(name))
                .unwrap()
                .trim(),
        )
        .unwrap_or(Value::Null)
    };
    let codes = std::fs::read_to_string(project.join("out/codes.txt")).unwrap();
    ev.record(
        "channel.cli",
        "process",
        json!({"codes": codes, "read": read("read.json"), "forged": read("forged.json"),
            "admit": read("admit.json"), "nested": read("nested.json"), "resolve": read("resolve.json"),
            "other": read("other.json")}),
    );
    let via_channel = read("read.json");
    assert_eq!(via_channel["status"], "succeeded", "{codes} {via_channel}");
    assert_eq!(via_channel["trace"]["taskId"], t.id);
    assert_eq!(via_channel["trace"]["principal"], "task");
    assert_eq!(via_channel["data"]["digest"], final_calc);
    let forged = read("forged.json");
    assert_eq!(
        forged["trace"]["taskId"], t.id,
        "the channel, not the env token"
    );
    assert_error(&read("admit.json"), "capability_denied");
    assert_error(&read("nested.json"), "capability_denied");
    assert_error(&read("resolve.json"), "unknown_command");
    assert_error(&read("other.json"), "task_not_found");
    assert!(
        codes.contains("legacy=") && !codes.contains("legacy=0"),
        "{codes}"
    );

    // --- Evidence.
    let summary = json!({
        "fixture": {"calc.c": {"initial": initial_calc, "final": final_calc}},
        "fixScript": {"executionId": script_id, "children": children.len(), "modelTurns": turns},
        "helperSha256": helper_sha,
        "prepares": prepares(&home).len(),
    });
    let (catalog_hash, catalog_version): (String, i64) =
        sqlx::query_as("SELECT catalog_hash, catalog_version FROM command_tasks WHERE id = ?")
            .bind(&fix.id)
            .fetch_one(&db)
            .await
            .unwrap();
    let script_domains: Vec<String> = sqlx::query_scalar(
        "SELECT domain_id FROM command_executions WHERE kind = 'script' AND domain_id IS NOT NULL",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let scratch = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join("rushdino-domains");
    let started = Instant::now();
    let (live_workers, scratch_left) = loop {
        let live: usize = script_domains.iter().map(|d| worker_pids(d).len()).sum();
        let left = script_domains
            .iter()
            .filter(|d| scratch.join(d).exists())
            .count();
        if (live == 0 && left == 0) || started.elapsed() > Duration::from_secs(10) {
            break (live, left);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let cleanup = json!({
        "scriptDomains": script_domains.len(),
        "liveWorkers": live_workers,
        "scratchDirsLeft": scratch_left,
    });
    ev.record("cleanup", "process", cleanup.clone());
    assert_eq!(live_workers, 0, "{cleanup}");
    assert_eq!(scratch_left, 0, "{cleanup}");
    let children_lines: String = children.iter().map(|c| format!("{c}\n")).collect();
    server.stop().await;
    let mut canaries: Vec<&str> = tokens.iter().map(String::as_str).collect();
    canaries.push(SECRET);
    canaries.push(PROVIDER_KEY);
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&scrub(&e.to_string(), &canaries)).unwrap())
        .collect();
    for event in &events {
        let text = event.to_string();
        assert!(!text.contains(PROVIDER_KEY) && !text.contains(SECRET));
    }
    let manifest = json!({
        "scenario": "H13 composed script worker (A03, A09, A10, A11)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backend": "process_supervisor (Seatbelt) + script_worker (QuickJS-NG via rquickjs 0.11.0)",
        "llm": "recorded /v1/chat/completions",
        "catalogHash": catalog_hash,
        "catalogVersion": catalog_version,
        "cleanup": cleanup,
        "summary": summary,
    });
    let dir = support::write_evidence(
        "script_worker",
        &manifest,
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it script_worker:: -- --nocapture\n",
        &[
            (
                "fixture.diff",
                "--- a/calc.c\n+++ b/calc.c\n-    return a - b;\n+    return a + b;\n".to_owned(),
            ),
            (
                "digests.json",
                serde_json::to_string_pretty(&json!({
                    "calc.c": {"before": initial_calc, "after": final_calc},
                    "fixSourceSha256": sha(FIX_JS.as_bytes()),
                    "helperSha256": helper_sha,
                }))
                .unwrap()
                    + "\n",
            ),
            ("children.jsonl", children_lines),
            ("checks.txt", CHECKS.to_owned()),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}
