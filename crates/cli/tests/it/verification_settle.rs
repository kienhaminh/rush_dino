//! A verification waits only for the task's admitted work that can act, and
//! names that work when it never settles; a command receipt whose write fails
//! is retried until it is recorded. Production `build_app_with_state`, real
//! migrations and listeners, the real `rushdino-supervisor`, actual Seatbelt
//! domains, HMAC and task credentials, a recorded LLM at the HTTP seam, and a
//! SQLite trigger that fails receipt writes for chosen request IDs. Evidence
//! goes to `$CARGO_TARGET_TMPDIR/verification_settle_*/`.
//!
//! Failure modes this guards:
//! - observations in flight, such as the caller's own long-poll of the
//!   verification, count as unsettled work, so a verification that loses the
//!   race to its first check waits out its bound and ends `incomplete`;
//! - one failed receipt write leaves its invocation `admitted`, so the
//!   request cannot be replayed and every later verification of the task
//!   ends `incomplete`;
//! - a receipt write that keeps failing is retried without end;
//! - a verification held up by unsettled work does not say which work.
use crate::support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use support::{
    Evidence, Http, IsolatedServer, free_port, head_commit,
    process::{
        admit_checks, call, configure, create_project, launch, rid, supervisor_binary,
        verification_settled, wait_exec, wait_run,
    },
    start_isolated_server,
};

const SECRET: &str = "settle-operator-secret-5e19";

const FAULT: &str = "
CREATE TABLE fault_block (request_id TEXT PRIMARY KEY);
CREATE TABLE fault_attempts (request_id TEXT NOT NULL);
CREATE TRIGGER fault_receipt BEFORE UPDATE OF state ON command_invocations
WHEN NEW.state = 'settled' AND EXISTS (SELECT 1 FROM fault_block WHERE request_id = NEW.request_id)
BEGIN
  INSERT INTO fault_attempts VALUES (NEW.request_id);
  SELECT RAISE(FAIL, 'injected receipt fault');
END;";

async fn recorded_llm(Json(_body): Json<Value>) -> String {
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// One project with a check-free task whose agent run has finished.
struct Setup {
    server: IsolatedServer,
    db: SqlitePool,
    port: u16,
    ws: String,
    task: String,
    token: String,
    _root: tempfile::TempDir,
}

impl Setup {
    async fn start() -> Option<Self> {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return None;
        }
        let llm_base = support::serve(
            Router::new().merge(crate::support::responses_mock::routes(post(recorded_llm))),
        )
        .await;
        let root_dir = tempfile::tempdir().expect("root");
        let root = root_dir.path().canonicalize().unwrap();
        let home = root.join(".rushdino");
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let port = free_port();
        let config = configure(
            &home,
            port,
            &llm_base,
            SECRET,
            true,
            &supervisor_binary(),
            Vec::new(),
        );
        let server = start_isolated_server(&home, config).await;
        let http = Http::new(port, Some(SECRET));
        let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
            .await
            .expect("observe db");
        let (alpha, ws) = create_project(&http, "alpha", &project).await;
        let (status, admitted) = admit_checks(&http, &alpha, json!([]), None).await;
        assert_eq!(status, 202, "{admitted}");
        wait_run(&http, admitted["data"]["runId"].as_str().unwrap()).await;
        Some(Self {
            server,
            db,
            port,
            ws,
            task: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
            token: admitted["data"]["credential"]["token"]
                .as_str()
                .unwrap()
                .to_owned(),
            _root: root_dir,
        })
    }

    fn http(&self) -> Http {
        Http::task(self.port, &self.token)
    }

    async fn verify(&self) -> Value {
        let th = self.http();
        let (status, task) = call(
            &th,
            "execution.get",
            &rid(),
            json!({"executionId": self.task}),
        )
        .await;
        assert_eq!(status, 200, "{task}");
        let (status, started) = call(
            &th,
            "execution.verify",
            &rid(),
            json!({"executionId": self.task, "expectedVersion": task["data"]["version"]}),
        )
        .await;
        assert_eq!(status, 202, "{started}");
        verification_settled(&th, &self.task).await
    }

    async fn scalar(&self, sql: &str, bind: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(bind)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}

/// Long-polls `execution` until `stop`, returning how many waits it made.
async fn observe(http: Http, execution: String, stop: Arc<AtomicBool>) -> usize {
    let (mut cursor, mut waits) = (0, 0);
    while !stop.load(Ordering::SeqCst) {
        let (status, waited) = wait_exec(
            &http,
            &execution,
            json!({"cursor": cursor, "timeoutMs": 5000}),
        )
        .await;
        assert_eq!(status, 200, "{waited}");
        cursor = waited["data"]["cursor"].as_i64().unwrap_or(cursor);
        waits += 1;
    }
    waits
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn observations_in_flight_do_not_hold_up_verification() {
    let Some(s) = Setup::start().await else {
        return;
    };
    let mut ev = Evidence::default();
    let (status, sleeper) = launch(
        &s.http(),
        &rid(),
        json!({"workspaceId": s.ws, "argv": ["/bin/sleep", "60"], "mode": "session", "timeoutMs": 120_000}),
    )
    .await;
    assert_eq!(status, 202, "{sleeper}");
    let sleeper = sleeper["executionId"].as_str().unwrap().to_owned();

    let stop = Arc::new(AtomicBool::new(false));
    let in_flight = "SELECT COUNT(*) FROM command_invocations WHERE task_id = ? \
                     AND command_id = 'execution.wait' AND state = 'admitted'";
    let mut observers = Vec::new();
    for count in 1..=2 {
        observers.push(tokio::spawn(observe(
            s.http(),
            sleeper.clone(),
            stop.clone(),
        )));
        let started = Instant::now();
        while s.scalar(in_flight, &s.task).await < count {
            assert!(started.elapsed() < Duration::from_secs(30), "no wait");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(2500)).await;
    }

    let started = Instant::now();
    let settled = s.verify().await;
    let took = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    let mut waits = Vec::new();
    for observer in observers {
        waits.push(observer.await.unwrap());
    }
    ev.record(
        "verify.observed",
        "http",
        json!({"verification": settled["verification"], "tookMs": took.as_millis() as u64,
            "observerWaits": waits}),
    );
    assert_eq!(settled["verification"]["outcome"], "no_checks", "{settled}");
    assert!(took < Duration::from_secs(15), "took {took:?}: {settled}");

    s.server.stop().await;
    support::write_evidence(
        "verification_settle_observations",
        &json!({"scenario": "observations in flight do not hold up a verification",
            "commit": head_commit(), "os": std::env::consts::OS}),
        &ev.events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it verification_settle::observations -- --nocapture\n",
        &[],
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_receipt_writes_are_retried_and_named() {
    let Some(s) = Setup::start().await else {
        return;
    };
    let mut ev = Evidence::default();
    sqlx::raw_sql(FAULT)
        .execute(&s.db)
        .await
        .expect("install the receipt fault");
    let attempts = "SELECT COUNT(*) FROM fault_attempts WHERE request_id = ?";
    let receipt = |request: &'static str| {
        let db = s.db.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT state FROM command_invocations WHERE request_id = ?",
            )
            .bind(request)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    let get = json!({"executionId": s.task});

    // A receipt write that fails and then recovers is retried until recorded.
    sqlx::query("INSERT INTO fault_block VALUES ('flaky')")
        .execute(&s.db)
        .await
        .unwrap();
    let pending = tokio::spawn({
        let (th, get) = (s.http(), get.clone());
        async move { call(&th, "execution.get", "flaky", get).await }
    });
    let started = Instant::now();
    while s.scalar(attempts, "flaky").await == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no receipt write"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sqlx::query("DELETE FROM fault_block WHERE request_id = 'flaky'")
        .execute(&s.db)
        .await
        .unwrap();
    let (status, flaky) = pending.await.unwrap();
    assert_eq!(status, 200, "{flaky}");
    let (status, replayed) = call(&s.http(), "execution.get", "flaky", get).await;
    let recovered = json!({
        "failedWrites": s.scalar(attempts, "flaky").await,
        "receipt": receipt("flaky").await,
        "replayStatus": status,
        "replayed": replayed["replayed"],
    });
    ev.record("receipt.recovered", "http+db", recovered.clone());
    assert_eq!(recovered["receipt"], "settled", "{recovered}");
    assert_eq!(status, 200, "{replayed}");
    assert_eq!(replayed["replayed"], true, "{replayed}");
    assert_eq!(
        replayed["invocationId"], flaky["invocationId"],
        "{replayed}"
    );

    // A receipt write that keeps failing stops after its retries and names
    // itself when it holds up a verification.
    sqlx::query("INSERT INTO fault_block VALUES ('lost')")
        .execute(&s.db)
        .await
        .unwrap();
    let (status, lost) = call(
        &s.http(),
        "files.write",
        "lost",
        json!({"workspaceId": s.ws, "path": "notes.txt", "content": "kept\n", "createOnly": true}),
    )
    .await;
    assert_eq!(status, 200, "{lost}");
    let abandoned = json!({
        "failedWrites": s.scalar(attempts, "lost").await,
        "receipt": receipt("lost").await,
    });
    ev.record("receipt.abandoned", "http+db", abandoned.clone());
    assert_eq!(abandoned["failedWrites"], 7, "{abandoned}");
    assert_eq!(abandoned["receipt"], "admitted", "{abandoned}");
    let settled = s.verify().await;
    let detail = &settled["verification"]["detail"];
    ev.record("verify.unsettled", "http", settled["verification"].clone());
    assert_eq!(
        settled["verification"]["outcome"], "incomplete",
        "{settled}"
    );
    assert_eq!(detail["reason"], "admitted_work_unsettled", "{settled}");
    assert_eq!(detail["invocations"], 1, "{settled}");
    let unsettled = &detail["unsettled"][0];
    assert_eq!(unsettled["requestId"], "lost", "{settled}");
    assert_eq!(unsettled["commandId"], "files.write", "{settled}");
    assert_eq!(unsettled["invocationId"], lost["invocationId"], "{settled}");

    s.server.stop().await;
    support::write_evidence(
        "verification_settle_receipts",
        &json!({"scenario": "command receipts survive a failed write",
            "commit": head_commit(), "os": std::env::consts::OS}),
        &ev.events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it verification_settle::failed_receipt -- --nocapture\n",
        &[],
    );
}
