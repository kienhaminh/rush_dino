//! H14: pinned deterministic checks verified against an immutable final
//! workspace snapshot (A03, A27). Production `build_app_with_state`, real
//! migrations and listeners, the real `rushdino` and `rushdino-supervisor`
//! binaries, actual Seatbelt domains, HMAC and task credentials and a
//! recorded LLM at the HTTP seam. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/verified_checks/`.
//!
//! Failure modes this guards:
//! - a task reaches `succeeded` from a caller-supplied verdict, a script,
//!   a process exit or an earlier/unrelated successful process;
//! - checks run against the live, still-editable workspace instead of an
//!   immutable snapshot, or can write into the source they check;
//! - a pinned check script or test is edited after admission, or the
//!   stored check definitions are rewritten, and verification still passes;
//! - an edit of the target during or after checking leaves a success that
//!   does not match the workspace;
//! - a check result is not bound to its check, command digest, evaluator,
//!   criteria version, execution, evidence artifact and snapshot digest;
//! - ordinary admissions, released work or live processes keep changing the
//!   workspace while it is verified;
//! - a failed, incomplete or stale verification resets or charges the
//!   task's consumed budget, or an expired deadline lets checks continue;
//! - natural-language criteria are marked verified without the independent
//!   Verifier; a task without checks succeeds;
//! - a stale expected version transitions the task; a script verifies its
//!   own task from inside a domain;
//! - the verification receipt is unreachable after success or cannot be
//!   replayed; earlier failed attempts disappear from the history;
//! - a verification outlives its server: it stays running, its check is
//!   relaunched or left running, or its copy is removed under a live check;
//! - an interrupted task starts a verification;
//! - an existing database loses task grants or interruption marks when the
//!   lifecycle states are added.
mod support;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use axum::{routing::post, Json, Router};
use rushdino_common::AppConfig;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use support::{
    assert_error, cli, free_port, head_commit,
    process::{
        add_conversation, call, configure, create_project, developer_dir, launch, rid, scrub,
        sdk_path, settle, sh, sha, supervisor_binary, tool, wait_run, Task,
    },
    renew, start_isolated_server, Evidence, Http, PROVIDER_KEY,
};

const SECRET: &str = "h14-operator-secret-3c92";

const CALC_GOOD: &str = "int add(int a, int b) {\n    return a + b;\n}\n";
const CALC_BAD: &str = "int add(int a, int b) {\n    return a - b;\n}\n";

const TEST_C: &str = "#include <stdio.h>\n\
int add(int a, int b);\n\
int main(void) {\n    int got = add(2, 3);\n    printf(\"add(2,3)=%d\\n\", got);\n    return got == 5 ? 0 : 1;\n}\n";

const CHECK_SH: &str =
    "set -e\n\"$CC\" -isysroot \"$SDKROOT\" -o out/calc calc.c test_calc.c\n./out/calc\n";

const FIX_JS: &str = r#"
const src = await rd.call("files.read", {workspaceId: input.ws, path: "calc.c"});
const edit = await rd.call("files.patch", {workspaceId: input.ws, path: "calc.c", expectedDigest: src.data.digest,
  replacements: [{oldText: "return a - b;", newText: "return a + b;", replaceAll: false}]});
const nested = await rd.call("execution.verify", {executionId: input.task, expectedVersion: 1});
return {edit: edit.status, nested: nested.status, nestedCode: nested.error && nested.error.code};
"#;

const CHECKS: &str = "A27 admission under an unrelated project conversation is project_mismatch; checks naming another project's workspace are not_found\n\
A27 check definitions are closed: unknown fields, duplicate ids, argv on semantic criteria, escaping or overlapping outputs and missing pinned files are refused\n\
A03 each check result binds check id, criterion, evaluator, criteria version, command digest, execution, invocation, evidence artifact and snapshot digest\n\
A03 verify refuses a verdict field and a stale expectedVersion without transitioning the task\n\
A03 verifying freezes mutations and stops live processes of the task; the lifecycle stays observable\n\
A03 an earlier successful process does not satisfy completion; failed checks return awaiting_agent with unchanged consumed admissions\n\
A03 an edit of a pinned check file returns check_definition_changed; stored definitions cannot be rewritten\n\
A27 an edit of the target while checks run returns target_changed although the snapshot passed\n\
A03 complete passing checks on an unchanged target transition verifying to succeeded with a receipt; earlier failed attempts stay in the history\n\
A03 after success mutations are task_inactive; the receipt, its artifact and receipt lookup stay readable and the receipt replays\n\
A03 checks read a read-only source and write only granted outputs\n\
A03 natural-language criteria return verification_unavailable; a task without checks returns no_checks\n\
A03 a task deadline during checks stops the check and expires the task\n\
A03 a script cannot verify its own task through the task channel\n\
A03 a verification whose server is lost ends interrupted with incomplete checks; its check is stopped, never relaunched, and its copy removed only after the stop\n\
A03 an interrupted task cannot start a verification\n";

async fn recorded_llm(Json(_body): Json<Value>) -> String {
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Operator admission with `checks` and optional `limits`; returns the
/// status and envelope unchanged.
async fn admit_checks(
    http: &Http,
    project: &str,
    conversation: &str,
    checks: Value,
    limits: Option<Value>,
) -> (u16, Value) {
    let mut arguments = json!({
        "projectId": project,
        "conversationId": conversation,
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

async fn admitted(
    http: &Http,
    project: &str,
    conversation: &str,
    checks: Value,
    limits: Option<Value>,
) -> (Task, Value) {
    let (status, receipt) = admit_checks(http, project, conversation, checks, limits).await;
    assert_eq!(status, 202, "{receipt}");
    let task = Task {
        id: receipt["data"]["taskId"].as_str().unwrap().to_owned(),
        run: receipt["data"]["runId"].as_str().unwrap().to_owned(),
        token: receipt["data"]["credential"]["token"]
            .as_str()
            .unwrap()
            .to_owned(),
    };
    assert_eq!(wait_run(http, &task.run).await["state"], "completed");
    (task, receipt)
}

async fn task_view(http: &Http, task: &str) -> Value {
    let (status, got) = call(http, "execution.get", &rid(), json!({"executionId": task})).await;
    assert_eq!(status, 200, "{got}");
    got["data"].clone()
}

async fn verify(http: &Http, task: &str, version: i64) -> (u16, Value) {
    call(
        http,
        "execution.verify",
        &rid(),
        json!({"executionId": task, "expectedVersion": version}),
    )
    .await
}

/// Long-polls the task until its verification settles.
async fn settled(http: &Http, task: &str) -> Value {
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

async fn db_scalar(db: &SqlitePool, sql: &str, task: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(task)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn admissions(db: &SqlitePool, task: &str) -> i64 {
    db_scalar(
        db,
        "SELECT admissions_used FROM command_tasks WHERE id = ?",
        task,
    )
    .await
}

fn check<'a>(verification: &'a Value, id: &str) -> &'a Value {
    verification["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["checkId"] == id)
        .unwrap_or_else(|| panic!("no check {id} in {verification}"))
}

/// The bindings every executed check result carries.
fn assert_bound(verification: &Value, id: &str) {
    let c = check(verification, id);
    for key in [
        "criterion",
        "evaluator",
        "commandSha256",
        "executionId",
        "invocationId",
        "evidenceArtifactId",
        "snapshotSha256",
    ] {
        assert!(c[key].is_string(), "{key} missing from {c}");
    }
    assert_eq!(c["criteriaVersion"], 1, "{c}");
    assert_eq!(
        c["snapshotSha256"], verification["snapshots"][0]["manifestSha256"],
        "{verification}"
    );
}

fn write_fixture(project: &Path) {
    std::fs::write(project.join("calc.c"), CALC_GOOD).unwrap();
    std::fs::write(project.join("test_calc.c"), TEST_C).unwrap();
    std::fs::write(project.join("check.sh"), CHECK_SH).unwrap();
    std::fs::write(project.join("notes.txt"), "notes\n").unwrap();
    std::fs::create_dir_all(project.join("out")).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)]
async fn pinned_checks_verify_an_immutable_final_snapshot() {
    let mut ev = Evidence::default();
    let llm_base =
        support::serve(Router::new().route("/v1/chat/completions", post(recorded_llm))).await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    write_fixture(&project);
    let helper = supervisor_binary();
    let helper_sha = sha(&std::fs::read(&helper).unwrap());
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let port = free_port();
    let read_roots: Vec<PathBuf> = if macos { vec![developer_dir()] } else { vec![] };
    let config = configure(&home, port, &llm_base, SECRET, true, &helper, read_roots);
    let server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws, alpha_c) = create_project(&http, "alpha", &project).await;
    let beta_dir = root.join("beta");
    std::fs::create_dir_all(&beta_dir).unwrap();
    let (_, beta_ws, beta_c) = create_project(&http, "beta", &beta_dir).await;
    let mut tokens: Vec<String> = Vec::new();

    if !macos {
        let (status, refused) = admit_checks(&http, &alpha, &alpha_c, json!([]), None).await;
        assert_eq!(status, 202, "{refused}");
        let t = refused["data"]["taskId"].as_str().unwrap().to_owned();
        let (status, unavailable) = verify(&http, &t, 1).await;
        assert_eq!(status, 503, "{unavailable}");
        assert_error(&unavailable, "sandbox_unavailable");
        server.stop().await;
        support::write_evidence(
            "verified_checks",
            &json!({"scenario": "H14 verified checks (A03, A27)", "commit": head_commit(),
                "os": std::env::consts::OS, "result": "sandbox_unavailable on an unsupported host"}),
            &ev.events,
            "cargo test -p rushdino-cli --test verified_checks\n",
            &[],
        );
        return;
    }
    let sdk = sdk_path();
    let clang = tool("clang").expect("clang");
    let env = json!({"SDKROOT": sdk, "CC": clang, "LANG": "C"});
    let calc_test = json!({
        "id": "calc-test",
        "criterion": "add(2,3) returns 5 under the pinned test",
        "evaluator": "deterministic",
        "workspaceId": ws,
        "argv": ["/bin/sh", "check.sh"],
        "env": env,
        "outputs": ["out"],
        "pinnedPaths": ["check.sh", "test_calc.c"],
        "timeoutMs": 60_000,
        "expect": {"exitCode": 0},
    });
    let slow_lint = json!({
        "id": "no-todo",
        "criterion": "calc.c has no TODO marker",
        "evaluator": "deterministic",
        "workspaceId": ws,
        "argv": sh("sleep 2; ! grep -q TODO calc.c"),
        "timeoutMs": 30_000,
    });

    // --- A27: admission under another project, and closed check definitions.
    let (status, mismatch) = admit_checks(&http, &alpha, &beta_c, json!([]), None).await;
    ev.record("A27.project-mismatch", "http", mismatch.clone());
    assert_eq!(status, 403, "{mismatch}");
    assert_error(&mismatch, "project_mismatch");
    let mut foreign = calc_test.clone();
    foreign["workspaceId"] = json!(beta_ws);
    let refusals = [
        ("foreign-workspace", json!([foreign]), "not_found"),
        (
            "verdict-field",
            json!([{"id": "x", "criterion": "c", "evaluator": "deterministic", "workspaceId": ws,
                "argv": ["/usr/bin/true"], "verdict": "passed"}]),
            "invalid_arguments",
        ),
        (
            "duplicate-id",
            json!([slow_lint.clone(), slow_lint.clone()]),
            "invalid_arguments",
        ),
        (
            "semantic-argv",
            json!([{"id": "s", "criterion": "readable", "evaluator": "semantic", "argv": ["/usr/bin/true"]}]),
            "invalid_arguments",
        ),
        (
            "escaping-output",
            json!([{"id": "o", "criterion": "c", "evaluator": "deterministic", "workspaceId": ws,
                "argv": ["/usr/bin/true"], "outputs": ["../elsewhere"]}]),
            "invalid_arguments",
        ),
        (
            "pinned-output",
            json!([{"id": "p", "criterion": "c", "evaluator": "deterministic", "workspaceId": ws,
                "argv": ["/usr/bin/true"], "outputs": ["out"], "pinnedPaths": ["out/calc"]}]),
            "invalid_arguments",
        ),
        (
            "missing-pinned",
            json!([{"id": "m", "criterion": "c", "evaluator": "deterministic", "workspaceId": ws,
                "argv": ["/usr/bin/true"], "pinnedPaths": ["absent.sh"]}]),
            "not_found",
        ),
    ];
    for (case, checks, code) in refusals {
        let (_, refused) = admit_checks(&http, &alpha, &alpha_c, checks, None).await;
        ev.record(&format!("A27.checks.{case}"), "http", refused.clone());
        assert_error(&refused, code);
    }

    // --- Task A: checks pinned at admission.
    let conversation = add_conversation(&http, &alpha, "fix").await;
    let (a, a_receipt) = admitted(
        &http,
        &alpha,
        &conversation,
        json!([calc_test, slow_lint]),
        None,
    )
    .await;
    tokens.push(a.token.clone());
    ev.record("A03.admitted", "http", a_receipt["data"]["checks"].clone());
    let pinned = &a_receipt["data"]["checks"];
    assert_eq!(pinned["criteriaVersion"], 1, "{a_receipt}");
    assert_eq!(
        pinned["ids"],
        json!(["calc-test", "no-todo"]),
        "{a_receipt}"
    );
    let checks_sha = pinned["sha256"].as_str().unwrap().to_owned();
    let ah = a.http(port);

    // An earlier process succeeds, then the code is broken.
    let (status, early) = launch(
        &ah,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sh", "check.sh"], "env": env, "mode": "oneshot", "timeoutMs": 60_000}),
    )
    .await;
    assert_eq!(status, 202, "{early}");
    let early = settle(&ah, early["executionId"].as_str().unwrap()).await;
    ev.record("A03.earlier-success", "http", early["data"].clone());
    assert_eq!(early["data"]["state"], "succeeded", "{early}");
    let (status, read) = call(
        &ah,
        "files.read",
        &rid(),
        json!({"workspaceId": ws, "path": "calc.c"}),
    )
    .await;
    assert_eq!(status, 200, "{read}");
    let (status, broke) = call(
        &ah,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "calc.c", "content": CALC_BAD, "expectedDigest": read["data"]["digest"]}),
    )
    .await;
    assert_eq!(status, 200, "{broke}");
    let (status, session) = launch(
        &ah,
        &rid(),
        json!({"workspaceId": ws, "argv": ["/bin/sleep", "60"], "mode": "session", "timeoutMs": 120_000}),
    )
    .await;
    assert_eq!(status, 202, "{session}");
    let session_id = session["executionId"].as_str().unwrap().to_owned();

    // Verify refuses a verdict and a stale version without transitioning.
    let view = task_view(&ah, &a.id).await;
    assert_eq!(view["kind"], "task", "{view}");
    assert_eq!(view["state"], "running", "{view}");
    let version = view["version"].as_i64().unwrap();
    let (status, verdict) = call(
        &ah,
        "execution.verify",
        &rid(),
        json!({"executionId": a.id, "expectedVersion": version, "verdict": "passed"}),
    )
    .await;
    ev.record("A03.verdict-refused", "http", verdict.clone());
    assert_eq!(status, 400, "{verdict}");
    assert_error(&verdict, "invalid_arguments");
    let (status, stale) = verify(&ah, &a.id, version - 1).await;
    ev.record("A03.stale-version", "http", stale.clone());
    assert_eq!(status, 409, "{stale}");
    assert_error(&stale, "version_conflict");
    assert_eq!(task_view(&ah, &a.id).await["state"], "running");

    // Verification 1: the earlier success does not count; the broken code fails.
    let used_before = admissions(&db, &a.id).await;
    let (status, started) = verify(&ah, &a.id, version).await;
    ev.record("A03.verify-1", "http", started.clone());
    assert_eq!(status, 202, "{started}");
    assert_eq!(started["status"], "accepted", "{started}");
    assert_eq!(started["executionId"], a.id, "{started}");
    assert_eq!(started["data"]["state"], "verifying", "{started}");
    let (status, frozen) = call(
        &ah,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "notes.txt", "content": "frozen?\n", "createOnly": false}),
    )
    .await;
    ev.record("A03.frozen", "http", frozen.clone());
    assert_eq!(status, 409, "{frozen}");
    assert_error(&frozen, "task_inactive");
    let first = settled(&ah, &a.id).await;
    ev.record("A03.verify-1.settled", "http", first.clone());
    assert_eq!(first["state"], "awaiting_agent", "{first}");
    let v1 = &first["verification"];
    assert_eq!(v1["state"], "failed", "{first}");
    assert_eq!(v1["outcome"], "checks_failed", "{first}");
    assert_eq!(v1["checksSha256"], checks_sha, "{first}");
    assert_eq!(check(v1, "calc-test")["result"], "failed", "{first}");
    assert_eq!(check(v1, "calc-test")["exitCode"], 1, "{first}");
    assert_eq!(check(v1, "no-todo")["result"], "passed", "{first}");
    assert_bound(v1, "calc-test");
    assert_bound(v1, "no-todo");
    assert_ne!(
        check(v1, "calc-test")["executionId"],
        early["data"]["executionId"],
        "a fresh execution, not the earlier success"
    );
    assert_eq!(
        admissions(&db, &a.id).await,
        used_before,
        "verification does not charge or reset admissions"
    );
    let (status, evidence) = call(
        &ah,
        "artifact.get",
        &rid(),
        json!({"artifactId": check(v1, "calc-test")["evidenceArtifactId"]}),
    )
    .await;
    assert_eq!(status, 200, "{evidence}");
    let evidence_doc: Value =
        serde_json::from_str(evidence["data"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        evidence_doc["output"]["stdout"]["content"], "add(2,3)=-1\n",
        "{evidence_doc}"
    );
    let stopped = settle(&ah, &session_id).await;
    ev.record("A03.session-stopped", "http", stopped["data"].clone());
    assert_eq!(stopped["data"]["state"], "cancelled", "{stopped}");
    assert_eq!(stopped["data"]["stopReason"], "verification", "{stopped}");
    assert_eq!(stopped["data"]["cleanup"], "confirmed_stopped", "{stopped}");

    // A pinned check file is edited: the definition changed.
    let (_, read) = call(
        &ah,
        "files.read",
        &rid(),
        json!({"workspaceId": ws, "path": "check.sh"}),
    )
    .await;
    let original_check = read["data"]["digest"].as_str().unwrap().to_owned();
    let (status, gamed) = call(
        &ah,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "check.sh", "content": "exit 0\n", "expectedDigest": original_check}),
    )
    .await;
    assert_eq!(status, 200, "{gamed}");
    let version = task_view(&ah, &a.id).await["version"].as_i64().unwrap();
    let (status, started) = verify(&ah, &a.id, version).await;
    assert_eq!(status, 202, "{started}");
    let second = settled(&ah, &a.id).await;
    ev.record("A03.verify-2.settled", "http", second.clone());
    assert_eq!(second["state"], "awaiting_agent", "{second}");
    assert_eq!(
        second["verification"]["outcome"], "check_definition_changed",
        "{second}"
    );
    let (status, restored) = call(
        &ah,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "check.sh", "content": CHECK_SH, "expectedDigest": sha(b"exit 0\n")}),
    )
    .await;
    assert_eq!(status, 200, "{restored}");
    let rewrite = sqlx::query("UPDATE command_tasks SET checks = '[]' WHERE id = ?")
        .bind(&a.id)
        .execute(&db)
        .await;
    ev.record(
        "A03.definitions-protected",
        "db",
        json!({"error": rewrite.as_ref().err().map(ToString::to_string)}),
    );
    assert!(rewrite.is_err(), "stored check definitions are immutable");

    // A composed script fixes the code; it cannot verify its own task.
    let (status, fix) = call(
        &ah,
        "exec.script",
        &rid(),
        json!({"source": FIX_JS, "input": {"ws": ws, "task": a.id}}),
    )
    .await;
    assert_eq!(status, 202, "{fix}");
    let fixed = settle(&ah, fix["executionId"].as_str().unwrap()).await;
    ev.record("A03.fix-script", "http", fixed["data"]["script"].clone());
    assert_eq!(fixed["data"]["state"], "succeeded", "{fixed}");
    let value = &fixed["data"]["script"]["value"];
    assert_eq!(value["edit"], "succeeded", "{fixed}");
    assert_eq!(value["nested"], "failed", "{fixed}");
    assert_eq!(value["nestedCode"], "capability_denied", "{fixed}");
    assert_eq!(task_view(&ah, &a.id).await["state"], "awaiting_agent");

    // The operator edits the target while the checks run.
    let version = task_view(&ah, &a.id).await["version"].as_i64().unwrap();
    let (status, started) = verify(&ah, &a.id, version).await;
    assert_eq!(status, 202, "{started}");
    let waited = Instant::now();
    loop {
        let view = task_view(&ah, &a.id).await;
        let running = view["verification"]["checks"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["checkId"] == "no-todo"));
        if running {
            break;
        }
        assert!(waited.elapsed() < Duration::from_secs(60), "{view}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::write(project.join("notes.txt"), "edited during verification\n").unwrap();
    let third = settled(&ah, &a.id).await;
    ev.record("A27.verify-3.settled", "http", third.clone());
    assert_eq!(third["state"], "awaiting_agent", "{third}");
    let v3 = &third["verification"];
    assert_eq!(v3["outcome"], "target_changed", "{third}");
    assert_eq!(check(v3, "calc-test")["result"], "passed", "{third}");
    assert_eq!(check(v3, "no-todo")["result"], "passed", "{third}");
    assert_eq!(v3["targetAfter"][0]["unchanged"], false, "{third}");
    assert!(v3["receipt"].is_null(), "{third}");

    // Verification 4 through the CLI: complete passing checks, unchanged target.
    let version = task_view(&ah, &a.id).await["version"].as_i64().unwrap();
    let version_text = version.to_string();
    let cli_args = [
        "execution",
        "verify",
        "--execution-id",
        &a.id,
        "--expected-version",
        &version_text,
        "--task-id",
        &a.id,
    ];
    let out = cli(&home, &cli_args).await;
    ev.cli("A03.verify-4.cli", &cli_args, &out);
    let started = out.envelope();
    assert_eq!(started["status"], "accepted", "{started}");
    let fourth = settled(&ah, &a.id).await;
    ev.record("A03.verify-4.settled", "http", fourth.clone());
    assert_eq!(fourth["state"], "succeeded", "{fourth}");
    let v4 = fourth["verification"].clone();
    assert_eq!(v4["state"], "passed", "{fourth}");
    assert_eq!(v4["outcome"], "verified", "{fourth}");
    assert_bound(&v4, "calc-test");
    assert_bound(&v4, "no-todo");
    let receipt = v4["receipt"].clone();
    assert_eq!(receipt["taskId"], a.id, "{receipt}");
    assert_eq!(receipt["checksSha256"], checks_sha, "{receipt}");
    assert_eq!(receipt["criteriaVersion"], 1, "{receipt}");
    assert_eq!(receipt["evaluator"]["kind"], "deterministic", "{receipt}");
    assert_eq!(
        receipt["evaluator"]["helperSha256"], helper_sha,
        "{receipt}"
    );
    assert_eq!(
        receipt["snapshots"][0]["manifestSha256"], v4["snapshots"][0]["manifestSha256"],
        "{receipt}"
    );
    let history: Vec<&str> = fourth["verifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(
        history,
        [
            "checks_failed",
            "check_definition_changed",
            "target_changed",
            "verified"
        ],
        "{fourth}"
    );
    let (status, stored) = call(
        &ah,
        "artifact.get",
        &rid(),
        json!({"artifactId": v4["receiptArtifactId"]}),
    )
    .await;
    assert_eq!(status, 200, "{stored}");
    let stored_receipt = stored["data"]["content"].as_str().unwrap().to_owned();
    assert_eq!(sha(stored_receipt.as_bytes()), v4["receiptSha256"], "{v4}");
    let (status, manifest_art) = call(
        &ah,
        "artifact.get",
        &rid(),
        json!({"artifactId": v4["snapshots"][0]["manifestArtifactId"]}),
    )
    .await;
    assert_eq!(status, 200, "{manifest_art}");
    let snapshot_manifest: Value =
        serde_json::from_str(manifest_art["data"]["content"].as_str().unwrap()).unwrap();
    let request_id = started["requestId"].as_str().unwrap().to_owned();
    let (status, lookup) = http
        .get(&format!(
            "/api/commands/v1/receipts/{request_id}?taskId={}",
            a.id
        ))
        .await;
    assert_eq!(status, 202, "{lookup}");
    assert_eq!(lookup["replayed"], true, "{lookup}");

    // After success: no further mutation.
    let (status, late) = call(
        &ah,
        "files.write",
        &rid(),
        json!({"workspaceId": ws, "path": "notes.txt", "content": "late\n", "expectedDigest": sha(b"edited during verification\n")}),
    )
    .await;
    ev.record("A03.after-success", "http", late.clone());
    assert_eq!(status, 409, "{late}");
    assert_error(&late, "task_inactive");
    assert_eq!(late["error"]["details"]["state"], "succeeded", "{late}");

    // Replay: rebuild the verified snapshot from its manifest and run the check.
    let replay_dir = root.join("replay");
    std::fs::create_dir_all(replay_dir.join("out")).unwrap();
    for entry in snapshot_manifest["entries"].as_array().unwrap() {
        let path = entry["path"].as_str().unwrap();
        let bytes = std::fs::read(project.join(path)).unwrap();
        assert_eq!(sha(&bytes), entry["sha256"], "{path}");
        let target = replay_dir.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
    let replayed = std::process::Command::new("/bin/sh")
        .arg("check.sh")
        .current_dir(&replay_dir)
        .env("CC", &clang)
        .env("SDKROOT", &sdk)
        .output()
        .expect("replay");
    ev.record(
        "A03.replay",
        "process",
        json!({"exit": replayed.status.code(), "stdout": String::from_utf8_lossy(&replayed.stdout)}),
    );
    assert_eq!(replayed.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&replayed.stdout), "add(2,3)=5\n");

    // --- Task B: checks read a read-only source and write only outputs.
    let conversation = add_conversation(&http, &alpha, "confined").await;
    let (b, _) = admitted(
        &http,
        &alpha,
        &conversation,
        json!([
            {"id": "write-source", "criterion": "a check cannot rewrite its source", "evaluator": "deterministic",
                "workspaceId": ws, "argv": sh("echo hacked > calc.c")},
            {"id": "write-output", "criterion": "a check writes its granted output", "evaluator": "deterministic",
                "workspaceId": ws, "argv": sh("echo built > out/artifact.txt && cat out/artifact.txt"), "outputs": ["out"]},
        ]),
        None,
    )
    .await;
    tokens.push(b.token.clone());
    let bh = b.http(port);
    let before = sha(&std::fs::read(project.join("calc.c")).unwrap());
    let version = task_view(&bh, &b.id).await["version"].as_i64().unwrap();
    let (status, started) = verify(&bh, &b.id, version).await;
    assert_eq!(status, 202, "{started}");
    let confined = settled(&bh, &b.id).await;
    ev.record("A03.confined", "http", confined.clone());
    assert_eq!(confined["state"], "awaiting_agent", "{confined}");
    let vb = &confined["verification"];
    assert_eq!(vb["outcome"], "checks_failed", "{confined}");
    assert_eq!(check(vb, "write-source")["result"], "failed", "{confined}");
    assert_eq!(check(vb, "write-output")["result"], "passed", "{confined}");
    let (status, denied) = call(
        &bh,
        "artifact.get",
        &rid(),
        json!({"artifactId": check(vb, "write-source")["evidenceArtifactId"]}),
    )
    .await;
    assert_eq!(status, 200, "{denied}");
    let denied: Value = serde_json::from_str(denied["data"]["content"].as_str().unwrap()).unwrap();
    ev.record(
        "A03.confined.write-source",
        "http",
        denied["output"].clone(),
    );
    assert!(
        denied["output"]["stderr"]["content"]
            .as_str()
            .unwrap()
            .contains("Operation not permitted"),
        "{denied}"
    );
    assert_eq!(sha(&std::fs::read(project.join("calc.c")).unwrap()), before);
    assert!(
        !project.join("out/artifact.txt").exists(),
        "outputs stay in the snapshot"
    );

    // --- Task C: natural-language criteria need the independent Verifier.
    let conversation = add_conversation(&http, &alpha, "semantic").await;
    let (c, _) = admitted(
        &http,
        &alpha,
        &conversation,
        json!([{"id": "readable", "criterion": "The code is easy to read", "evaluator": "semantic"}]),
        None,
    )
    .await;
    tokens.push(c.token.clone());
    let chh = c.http(port);
    let version = task_view(&chh, &c.id).await["version"].as_i64().unwrap();
    let (status, _) = verify(&chh, &c.id, version).await;
    assert_eq!(status, 202);
    let semantic = settled(&chh, &c.id).await;
    ev.record("A03.semantic", "http", semantic.clone());
    assert_eq!(semantic["state"], "awaiting_agent", "{semantic}");
    assert_eq!(
        semantic["verification"]["outcome"], "verification_unavailable",
        "{semantic}"
    );
    assert_eq!(
        check(&semantic["verification"], "readable")["result"],
        "unavailable"
    );
    assert_eq!(
        db_scalar(
            &db,
            "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
            &c.id
        )
        .await,
        0,
        "nothing ran"
    );

    // --- Task D: no checks, nothing to verify.
    let conversation = add_conversation(&http, &alpha, "unchecked").await;
    let (d, _) = admitted(&http, &alpha, &conversation, json!([]), None).await;
    tokens.push(d.token.clone());
    let dh = d.http(port);
    let version = task_view(&dh, &d.id).await["version"].as_i64().unwrap();
    let (status, _) = verify(&dh, &d.id, version).await;
    assert_eq!(status, 202);
    let unchecked = settled(&dh, &d.id).await;
    ev.record("A03.no-checks", "http", unchecked.clone());
    assert_eq!(unchecked["state"], "awaiting_agent", "{unchecked}");
    assert_eq!(
        unchecked["verification"]["outcome"], "no_checks",
        "{unchecked}"
    );

    // --- Task E: the task deadline stops a running check.
    let conversation = add_conversation(&http, &alpha, "deadline").await;
    let (e, _) = admitted(
        &http,
        &alpha,
        &conversation,
        json!([{"id": "slow", "criterion": "never finishes in time", "evaluator": "deterministic",
            "workspaceId": ws, "argv": ["/bin/sleep", "60"]}]),
        Some(json!({"deadlineMs": 8000})),
    )
    .await;
    tokens.push(e.token.clone());
    let eh = e.http(port);
    let version = task_view(&eh, &e.id).await["version"].as_i64().unwrap();
    let (status, _) = verify(&eh, &e.id, version).await;
    assert_eq!(status, 202);
    let view = settled(&eh, &e.id).await;
    let expired = json!({"state": view["state"], "outcome": view["verification"]["outcome"]});
    ev.record("A03.expired", "http", expired.clone());
    assert_eq!(expired["state"], "expired", "{expired}");
    assert_eq!(expired["outcome"], "expired", "{expired}");
    let (check_state,): (String,) = sqlx::query_as(
        "SELECT state FROM command_executions WHERE task_id = ? ORDER BY created_at LIMIT 1",
    )
    .bind(&e.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(
        ["expired", "cancelled"].contains(&check_state.as_str()),
        "{check_state}"
    );

    // --- Task F: the server is lost while a check runs.
    let conversation = add_conversation(&http, &alpha, "lost").await;
    let (f, _) = admitted(
        &http,
        &alpha,
        &conversation,
        json!([{"id": "hang", "criterion": "outlives its server", "evaluator": "deterministic",
            "workspaceId": ws, "argv": ["/bin/sleep", "120"], "timeoutMs": 180_000}]),
        None,
    )
    .await;
    tokens.push(f.token.clone());
    let fh = f.http(port);
    let version = task_view(&fh, &f.id).await["version"].as_i64().unwrap();
    let (status, started) = verify(&fh, &f.id, version).await;
    assert_eq!(status, 202, "{started}");
    let lost_verification = started["data"]["verificationId"]
        .as_str()
        .unwrap()
        .to_owned();
    let started_at = Instant::now();
    let check_execution: String = loop {
        let running: Option<String> = sqlx::query_scalar(
            "SELECT id FROM command_executions WHERE task_id = ? AND state = 'running' AND domain_id IS NOT NULL",
        )
        .bind(&f.id)
        .fetch_optional(&db)
        .await
        .unwrap();
        if let Some(id) = running {
            break id;
        }
        assert!(
            started_at.elapsed() < Duration::from_secs(30),
            "the check never started"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let copy = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join("rushdino-verify")
        .join(&lost_verification);
    assert!(copy.exists(), "the check runs in its read-only copy");
    let launched = db_scalar(
        &db,
        "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
        &f.id,
    )
    .await;
    server.stop().await;
    let server = start_isolated_server(
        &home,
        AppConfig::load_from_path(&home.join("config.toml")).unwrap(),
    )
    .await;
    let (status, refused) = call(&fh, "execution.get", &rid(), json!({"executionId": f.id})).await;
    assert_eq!(status, 401, "{refused}");
    let fh = Http::task(port, &renew(&http, &home, &f.id).await);
    let started_at = Instant::now();
    let stop = loop {
        let copy_present = copy.exists();
        let (state, cleanup, reason): (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT state, cleanup, stop_reason FROM command_executions WHERE id = ?",
        )
        .bind(&check_execution)
        .fetch_one(&db)
        .await
        .unwrap();
        let stopped = cleanup.as_deref() == Some("confirmed_stopped");
        assert!(
            copy_present || stopped,
            "the copy was removed while its check could still act"
        );
        if !copy_present {
            break json!({"state": state, "cleanup": cleanup, "stopReason": reason});
        }
        assert!(
            started_at.elapsed() < Duration::from_secs(60),
            "the lost check was never stopped and released: {state} {cleanup:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let lost = task_view(&fh, &f.id).await;
    let relaunched = db_scalar(
        &db,
        "SELECT COUNT(*) FROM command_executions WHERE task_id = ?",
        &f.id,
    )
    .await;
    let recovered = json!({
        "state": lost["state"],
        "interruption": lost["interruption"],
        "verification": {"state": lost["verification"]["state"], "outcome": lost["verification"]["outcome"],
            "hang": check(&lost["verification"], "hang")["result"]},
        "check": stop,
        "executions": {"beforeLoss": launched, "afterRecovery": relaunched},
    });
    ev.record("A03.server-lost", "http", recovered.clone());
    assert_eq!(lost["state"], "awaiting_agent", "{recovered}");
    assert_eq!(lost["verification"]["state"], "failed", "{recovered}");
    assert_eq!(
        lost["verification"]["outcome"], "interrupted",
        "{recovered}"
    );
    assert_eq!(check(&lost["verification"], "hang")["result"], "incomplete");
    assert_eq!(stop["stopReason"], "host_lost", "{recovered}");
    assert_eq!(relaunched, launched, "a lost check is never relaunched");
    sqlx::query("UPDATE command_tasks SET interrupted_at = ? WHERE id = ?")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(&f.id)
        .execute(&db)
        .await
        .unwrap();
    let version = task_view(&fh, &f.id).await["version"].as_i64().unwrap();
    let (status, interrupted) = verify(&fh, &f.id, version).await;
    ev.record(
        "A03.server-lost.interrupted-verify",
        "http",
        json!({"status": status, "body": interrupted}),
    );
    assert_eq!(status, 409, "{interrupted}");
    assert_error(&interrupted, "task_inactive");
    assert_eq!(
        interrupted["error"]["details"]["state"], "awaiting_agent",
        "{interrupted}"
    );
    assert!(
        interrupted["error"]["details"]["interruptedAt"].is_string(),
        "{interrupted}"
    );

    // --- Evidence.
    let final_manifest = &receipt["snapshots"][0];
    let (catalog_hash, catalog_version): (String, i64) =
        sqlx::query_as("SELECT catalog_hash, catalog_version FROM command_tasks WHERE id = ?")
            .bind(&a.id)
            .fetch_one(&db)
            .await
            .unwrap();
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    let verifications: Vec<String> = sqlx::query_scalar("SELECT id FROM command_verifications")
        .fetch_all(&db)
        .await
        .unwrap();
    let domains: Vec<String> =
        sqlx::query_scalar("SELECT domain_id FROM command_executions WHERE domain_id IS NOT NULL")
            .fetch_all(&db)
            .await
            .unwrap();
    let started = Instant::now();
    let (copies_left, scratch_left) = loop {
        let copies = verifications
            .iter()
            .filter(|v| tmp.join("rushdino-verify").join(v).exists())
            .count();
        let scratch = domains
            .iter()
            .filter(|d| tmp.join("rushdino-domains").join(d).exists())
            .count();
        if (copies == 0 && scratch == 0) || started.elapsed() > Duration::from_secs(10) {
            break (copies, scratch);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let cleanup = json!({
        "verifications": verifications.len(),
        "snapshotCopiesLeft": copies_left,
        "domains": domains.len(),
        "domainScratchLeft": scratch_left,
    });
    ev.record("cleanup", "process", cleanup.clone());
    assert_eq!(copies_left, 0, "{cleanup}");
    assert_eq!(scratch_left, 0, "{cleanup}");
    server.stop().await;
    let mut canaries: Vec<&str> = tokens.iter().map(String::as_str).collect();
    canaries.push(SECRET);
    canaries.push(PROVIDER_KEY);
    let events: Vec<Value> = ev
        .events
        .iter()
        .map(|e| serde_json::from_str(&scrub(&e.to_string(), &canaries)).unwrap())
        .collect();
    let redacted_receipt = scrub(&stored_receipt, &canaries);
    let manifest = json!({
        "scenario": "H14 pinned checks verified against an immutable final snapshot (A03, A27)",
        "commit": head_commit(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backend": "process_supervisor (Seatbelt), read-only snapshot with granted outputs",
        "llm": "recorded /v1/chat/completions",
        "catalogHash": catalog_hash,
        "catalogVersion": catalog_version,
        "helperSha256": helper_sha,
        "checksSha256": checks_sha,
        "verifiedSnapshot": final_manifest,
        "receiptSha256": v4["receiptSha256"],
        "history": history,
        "cleanup": cleanup,
    });
    let dir = support::write_evidence(
        "verified_checks",
        &manifest,
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test verified_checks -- --nocapture\n\
         Offline replay of the receipt: materialize snapshot.json entries (sha256-checked) into an empty dir with out/, \
         then run `CC=$(xcrun --find clang) SDKROOT=$(xcrun --show-sdk-path) /bin/sh check.sh`; expect exit 0 and add(2,3)=5.\n",
        &[
            ("receipt.json", redacted_receipt + "\n"),
            (
                "snapshot.json",
                serde_json::to_string_pretty(&snapshot_manifest).unwrap() + "\n",
            ),
            (
                "fixture.diff",
                "--- a/calc.c (broken by the agent)\n+++ b/calc.c (fixed by exec.script)\n-    return a - b;\n+    return a + b;\n"
                    .to_owned(),
            ),
            ("checks.txt", CHECKS.to_owned()),
            (
                "digests.json",
                serde_json::to_string_pretty(&json!({
                    "calc.c": {"good": sha(CALC_GOOD.as_bytes()), "broken": sha(CALC_BAD.as_bytes()),
                        "fixed": sha(&std::fs::read(project.join("calc.c")).unwrap())},
                    "check.sh": {"pinned": sha(CHECK_SH.as_bytes()), "gamed": sha(b"exit 0\n")},
                    "test_calc.c": sha(TEST_C.as_bytes()),
                    "checksSha256": checks_sha,
                    "verifiedManifestSha256": final_manifest["manifestSha256"],
                    "receiptSha256": v4["receiptSha256"],
                    "helperSha256": helper_sha,
                }))
                .unwrap()
                    + "\n",
            ),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}
