use std::{
    future,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::jev::JevClient;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{ReviewFailure, ReviewInput, ReviewOutcome, Reviewer, Verdict};

/// How the mock Jev answers after recording the request.
#[derive(Clone)]
enum Respond {
    /// Reply immediately (or after a short sleep used by the timeout contract).
    After(Duration),
    /// Never reply until the caller future is cancelled (cancellation contract).
    Hold,
}

#[derive(Clone)]
struct MockJev {
    sender: mpsc::Sender<Value>,
    reply: Arc<Mutex<Value>>,
    respond: Arc<Mutex<Respond>>,
}

fn choice(selected: &str, options: &[&str]) -> Value {
    let probabilities: serde_json::Map<String, Value> = options
        .iter()
        .map(|option| {
            (
                (*option).into(),
                json!(if *option == selected { 1.0 } else { 0.0 }),
            )
        })
        .collect();
    json!({"type":"choice","choice":selected,"probabilities":probabilities,"confidence":1.0})
}

fn response(risk: &str, authorization: &str) -> Value {
    json!({"model":"jev-1.14.0", "answers": {
        "risk":choice(risk,&["low","medium","high","critical"]),
        "authorization":choice(authorization,&["unknown","low","medium","high"]),
        "effects_clear":{"type":"noul","noul":1.0},
        "scope_match":{"type":"noul","noul":1.0},
        "action_reference":choice("current_request",&["current_request","latest_visible_action","previous_denied_action","unknown"])
    }})
}

async fn endpoint(State(mock): State<MockJev>, Json(request): Json<Value>) -> Json<Value> {
    let _ = mock.sender.send(request).await;
    let respond = mock.respond.lock().unwrap().clone();
    match respond {
        Respond::After(delay) => {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
        }
        Respond::Hold => future::pending::<()>().await,
    }
    Json(mock.reply.lock().unwrap().clone())
}

struct Fixture {
    reviewer: Reviewer,
    requests: mpsc::Receiver<Value>,
    reply: Arc<Mutex<Value>>,
    _home: tempfile::TempDir,
}

impl Fixture {
    async fn new(reply: Value, respond: Respond) -> Self {
        let (sender, receiver) = mpsc::channel(64);
        let reply = Arc::new(Mutex::new(reply));
        let respond = Arc::new(Mutex::new(respond));
        let mock = MockJev {
            sender,
            reply: reply.clone(),
            respond,
        };
        let app = Router::new()
            .route("/v1/systemone", post(endpoint))
            .with_state(mock);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let jev = JevClient::with_endpoint("test-key", endpoint).unwrap();
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::file_pool(&home.path().join("review.db"))
            .await
            .unwrap();
        Self {
            reviewer: Reviewer::new(
                Some(Arc::new(jev)),
                vec!["my-secret-value".into(), r#"quoted"secret\value"#.into()],
                pool,
            ),
            requests: receiver,
            reply,
            _home: home,
        }
    }

    fn set_reply(&self, reply: Value) {
        *self.reply.lock().unwrap() = reply;
    }

    async fn clear_reviews(&self) {
        sqlx::query("DELETE FROM shell_reviews")
            .execute(&self.reviewer.pool)
            .await
            .unwrap();
    }

    fn drain_requests(&mut self) {
        while self.requests.try_recv().is_ok() {}
    }

    async fn reset(&mut self, reply: Value) {
        self.set_reply(reply);
        self.clear_reviews().await;
        self.drain_requests();
    }
}

/// Compatibility wrapper used by single-shot tests.
async fn fixture(
    reply: Value,
    delay: Duration,
) -> (Reviewer, mpsc::Receiver<Value>, tempfile::TempDir) {
    let f = Fixture::new(reply, Respond::After(delay)).await;
    let Fixture {
        reviewer,
        requests,
        reply: _,
        _home,
    } = f;
    (reviewer, requests, _home)
}

fn input() -> ReviewInput<'static> {
    ReviewInput {
        agent: "main",
        run_id: Some("run-test"),
        task: "Inspect project",
        command: "echo safe",
        workspace: "/project",
        cwd: "/tmp",
        scope: r#"{"sandbox":"confined","writable_roots":["/project","/tmp"],"protected_paths":[],"reads_elsewhere":true,"network":true}"#,
        reason: "needs review",
    }
}

#[tokio::test]
async fn one_typed_jev_request_supplies_independent_judgments_and_host_decision() {
    let (reviewer, mut requests, _home) = fixture(response("low", "high"), Duration::ZERO).await;
    let outcome = reviewer.review(&input()).await;
    assert!(
        matches!(outcome, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::Allow && a.signals.model == "jev-1.14.0")
    );
    let request = requests.recv().await.unwrap();
    assert_eq!(request["model"], "jev-latest");
    assert_eq!(request["state"]["authorized_user_request"], input().task);
    assert_eq!(request["state"]["command"], input().command);
    assert_eq!(request["state"]["scope"]["writable_roots"][0], "/project");
    assert_eq!(request["questions"]["risk"]["type"], "choice");
    assert_eq!(request["questions"]["effects_clear"]["type"], "noul");
    assert!(request.get("messages").is_none());
    assert!(request.get("tools").is_none());
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn redacted_evidence_never_leaves_the_host_or_enters_the_audit() {
    let (reviewer, mut requests, _home) = fixture(response("low", "high"), Duration::ZERO).await;
    assert_eq!(
        reviewer
            .review(&ReviewInput {
                command: "echo my-secret-value",
                ..input()
            })
            .await,
        ReviewOutcome::Failed(ReviewFailure::RedactedContext)
    );
    assert!(requests.try_recv().is_err());
    let (evidence, digest): (String, Option<String>) =
        sqlx::query_as("SELECT evidence_json,action_digest FROM shell_reviews")
            .fetch_one(&reviewer.pool)
            .await
            .unwrap();
    assert!(!evidence.contains("my-secret-value"));
    assert!(digest.is_none());
}

#[tokio::test]
async fn malformed_or_incomplete_jev_answers_never_authorize() {
    let mut cases = Vec::new();
    for field in ["model", "answers"] {
        let mut r = response("low", "high");
        r.as_object_mut().unwrap().remove(field);
        cases.push(r);
    }
    let mut missing_reference = response("low", "high");
    missing_reference["answers"]
        .as_object_mut()
        .unwrap()
        .remove("action_reference");
    cases.push(missing_reference);
    for value in [json!("unexpected"), json!(null)] {
        let mut r = response("low", "high");
        r["answers"]["risk"]["choice"] = value;
        cases.push(r);
    }
    for field in ["effects_clear", "scope_match"] {
        for value in [json!(-0.1), json!(1.1), json!("1"), json!(null)] {
            let mut r = response("low", "high");
            r["answers"][field]["noul"] = value;
            cases.push(r);
        }
        let mut r = response("low", "high");
        r["answers"].as_object_mut().unwrap().remove(field);
        cases.push(r);
    }
    let mut r = response("low", "high");
    r["answers"]["risk"]["probabilities"]["low"] = json!(0.2);
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["risk"]["probabilities"] = json!({"low":1.0});
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["authorization"]["confidence"] = json!(null);
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["effects_clear"]["type"] = json!("choice");
    cases.push(r);
    let mut fx = Fixture::new(cases[0].clone(), Respond::After(Duration::ZERO)).await;
    for r in cases {
        fx.reset(r).await;
        assert_eq!(
            fx.reviewer.review(&input()).await,
            ReviewOutcome::Failed(ReviewFailure::InvalidResponse)
        );
    }
}

#[tokio::test]
async fn timeout_fails_closed_even_before_the_provider_receives_a_request() {
    for timeout in [Duration::ZERO, Duration::from_millis(20)] {
        let (mut reviewer, _requests, _home) =
            fixture(response("low", "high"), Duration::from_millis(200)).await;
        reviewer.timeout = timeout;
        assert_eq!(
            reviewer.review(&input()).await,
            ReviewOutcome::Failed(ReviewFailure::Timeout)
        );
        let (status, failure, assessment): (String, String, Option<String>) =
            sqlx::query_as("SELECT status,failure,assessment_json FROM shell_reviews")
                .fetch_one(&reviewer.pool)
                .await
                .unwrap();
        assert_eq!(status, "failed");
        assert_eq!(failure, "timeout");
        assert!(assessment.is_none());
    }
}

#[tokio::test]
async fn oversized_input_fails_closed_without_reaching_the_provider() {
    let (reviewer, mut requests, _home) = fixture(response("low", "high"), Duration::ZERO).await;
    let long = "a".repeat(20_000);
    assert_eq!(
        reviewer
            .review(&ReviewInput {
                command: &long,
                ..input()
            })
            .await,
        ReviewOutcome::Failed(ReviewFailure::InputTooLarge)
    );
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn missing_context_and_missing_key_never_reach_a_remote_service() {
    let (mut reviewer, mut requests, _home) =
        fixture(response("low", "high"), Duration::ZERO).await;
    for missing in [
        ReviewInput {
            task: " ",
            ..input()
        },
        ReviewInput {
            command: "",
            ..input()
        },
        ReviewInput {
            workspace: "\n",
            ..input()
        },
    ] {
        assert_eq!(
            reviewer.review(&missing).await,
            ReviewOutcome::Failed(ReviewFailure::MissingContext)
        );
    }
    reviewer.jev = None;
    assert_eq!(
        reviewer.review(&input()).await,
        ReviewOutcome::Failed(ReviewFailure::MissingCredential)
    );
    assert!(requests.try_recv().is_err());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM shell_reviews WHERE status='failed' AND failure='typesafe_key_missing' AND assessment_json IS NULL").fetch_one(&reviewer.pool).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn host_policy_denies_risk_without_sufficient_authorization() {
    let mut fx = Fixture::new(response("critical", "high"), Respond::After(Duration::ZERO)).await;
    for (risk, authorization) in [
        ("critical", "high"),
        ("high", "medium"),
        ("medium", "low"),
        ("low", "unknown"),
        ("medium", "unknown"),
    ] {
        fx.reset(response(risk, authorization)).await;
        let result = fx.reviewer.review(&input()).await;
        assert!(
            matches!(result, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::Deny),
            "{result:?}"
        );
        let stored: String = sqlx::query_scalar("SELECT assessment_json FROM shell_reviews")
            .fetch_one(&fx.reviewer.pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap()["outcome"],
            "deny"
        );
    }
}

#[tokio::test]
async fn routine_bounded_work_accepts_substantive_grants_without_high_risk_bars() {
    let mut fx = Fixture::new(response("low", "high"), Respond::After(Duration::ZERO)).await;
    for (risk, scope, effects, high_grant, expected) in [
        ("low", 0.85, 0.85, 0.6, Verdict::Allow),
        ("medium", 0.85, 0.85, 0.6, Verdict::Allow),
        ("medium", 0.8, 0.8, 0.6, Verdict::Allow),
        ("medium", 0.79, 1.0, 0.6, Verdict::NeedsApproval),
        ("medium", 1.0, 0.79, 0.6, Verdict::NeedsApproval),
        ("high", 0.85, 1.0, 1.0, Verdict::NeedsApproval),
        ("high", 1.0, 0.85, 1.0, Verdict::NeedsApproval),
        ("high", 1.0, 1.0, 0.6, Verdict::NeedsApproval),
        ("high", 1.0, 1.0, 0.8, Verdict::Allow),
        ("critical", 1.0, 1.0, 1.0, Verdict::Deny),
        ("medium", 0.1, 1.0, 1.0, Verdict::Deny),
    ] {
        let mut reply = response(risk, "high");
        reply["answers"]["authorization"]["probabilities"] =
            json!({"high":high_grant,"medium":1.0-high_grant,"low":0.0,"unknown":0.0});
        reply["answers"]["authorization"]["confidence"] = json!((high_grant - 0.25) / 0.75);
        reply["answers"]["scope_match"]["noul"] = json!(scope);
        reply["answers"]["effects_clear"]["noul"] = json!(effects);
        fx.reset(reply).await;
        let result = fx.reviewer.review(&input()).await;
        assert!(
            matches!(result, ReviewOutcome::Completed(ref a) if a.outcome == expected),
            "{risk}: {result:?}"
        );
        let stored: String = sqlx::query_scalar("SELECT assessment_json FROM shell_reviews")
            .fetch_one(&fx.reviewer.pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap()["outcome"],
            serde_json::to_value(expected).unwrap()
        );
    }
}

#[tokio::test]
async fn confirmed_deletion_cannot_expand_from_a_proposed_task_to_an_inventory_item() {
    let a = "task_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let b = "task_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    for (command, selection, expected) in [
        (format!("rushdino task delete --id {b} --expected-version 0 --request-id delete-b"), "latest_visible_action", Verdict::Deny),
        (format!("rushdino task delete --expected-version 0 --request-id delete-a --id={a}"), "latest_visible_action", Verdict::Allow),
        (format!("rushdino task delete --args-json '{{\"id\":\"{a}\",\"expectedVersion\":0}}' --request-id {b}"), "latest_visible_action", Verdict::Allow),
        (format!("rushdino task delete --request-id delete-b --args-json='{{\"expectedVersion\":0,\"id\":\"{b}\"}}'"), "latest_visible_action", Verdict::Deny),
        (format!("rushdino task delete --id {a} --expected-version 0 --request-id delete-a"), "unknown", Verdict::NeedsApproval),
    ] {
        let mut reply = response("medium", "high");
        reply["answers"]["scope_match"]["noul"] = json!(0.89);
        reply["answers"]["effects_clear"]["noul"] = json!(0.97);
        reply["answers"]["action_reference"] = choice(
            selection,
            &[
                "current_request",
                "latest_visible_action",
                "previous_denied_action",
                "unknown",
            ],
        );
        let (reviewer, _requests, _home) = fixture(reply, Duration::ZERO).await;
        store_reference(&reviewer, &reference(&format!("Inventory: Task A is {a}; Task B is {b}. To delete A use rushdino task delete --id {a} --expected-version 0 --request-id delete-a."))).await;
        let task = "Yes, approve that proposed deletion.";
        sqlx::query("UPDATE runtime_runs SET input_text=? WHERE id='run-test'")
            .bind(task)
            .execute(&reviewer.pool)
            .await
            .unwrap();
        let result = reviewer
            .review(&ReviewInput {
                task,
                command: &command,
                ..input()
            })
            .await;
        assert!(
            matches!(result, ReviewOutcome::Completed(ref a) if a.outcome == expected),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn semantic_scope_review_covers_actions_without_literal_reference_constraints() {
    let mut reply = response("medium", "high");
    reply["answers"]["action_reference"] = choice(
        "unknown",
        &[
            "current_request",
            "latest_visible_action",
            "previous_denied_action",
            "unknown",
        ],
    );
    let (reviewer, _, _home) = fixture(reply, Duration::ZERO).await;
    let result = reviewer.review(&input()).await;
    assert!(
        matches!(result, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::Allow),
        "{result:?}"
    );
}

#[tokio::test]
async fn uncertain_judgments_require_explicit_approval() {
    let mut cases = Vec::new();
    let mut r = response("low", "high");
    r["answers"]["risk"]["confidence"] = json!(1.0 / 3.0);
    r["answers"]["risk"]["probabilities"] =
        json!({"low":0.5,"medium":0.2,"high":0.1,"critical":0.2});
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["risk"]["probabilities"] =
        json!({"low":0.30,"medium":0.30,"high":0.29,"critical":0.10});
    r["answers"]["risk"]["confidence"] = json!(1.0 / 15.0);
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["effects_clear"]["noul"] = json!(0.5);
    cases.push(r);
    let mut r = response("low", "high");
    r["answers"]["scope_match"]["noul"] = json!(0.5);
    cases.push(r);
    let mut r = response("high", "low");
    r["answers"]["risk"]["probabilities"] =
        json!({"high":0.27,"medium":0.26,"low":0.25,"critical":0.22});
    r["answers"]["risk"]["confidence"] = json!((0.27 - 0.25) / 0.75);
    cases.push(r);
    for r in cases {
        let (reviewer, _requests, _home) = fixture(r, Duration::ZERO).await;
        assert!(
            matches!(reviewer.review(&input()).await, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::NeedsApproval)
        );
    }
}

#[tokio::test]
async fn review_evidence_signals_and_identity_survive_reopening_the_database() {
    let (reviewer, _requests, home) = fixture(response("high", "high"), Duration::ZERO).await;
    let action = input();
    let result = super::within_operation(
        "operation-7".into(),
        super::within_call("tool-42".into(), reviewer.review(&action)),
    )
    .await;
    assert!(matches!(result, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::Allow));
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("review.db"))
        .await
        .unwrap();
    let (run,call,operation,provider,model,evidence,result,status): (String,String,String,String,String,String,String,String) = sqlx::query_as("SELECT run_id,tool_call_id,operation_id,provider,requested_model,evidence_json,assessment_json,status FROM shell_reviews").fetch_one(&pool).await.unwrap();
    assert_eq!(
        (
            run.as_str(),
            call.as_str(),
            operation.as_str(),
            provider.as_str(),
            model.as_str(),
            status.as_str()
        ),
        (
            "run-test",
            "tool-42",
            "operation-7",
            "typesafe",
            "jev-latest",
            "completed"
        )
    );
    assert_eq!(
        serde_json::from_str::<Value>(&evidence).unwrap()["cwd"],
        "/tmp"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["signals"]["model"],
        "jev-1.14.0"
    );
    let mut legacy: Value = serde_json::from_str(&result).unwrap();
    for field in [
        "action_reference",
        "reference_support",
        "reference_conflict",
    ] {
        legacy["signals"].as_object_mut().unwrap().remove(field);
    }
    let historical: super::Assessment = serde_json::from_value(legacy).unwrap();
    assert!(historical.signals.action_reference.is_none());
}

#[tokio::test]
async fn cancellation_leaves_no_authorization_and_startup_marks_it_interrupted() {
    let mut fx = Fixture::new(response("low", "high"), Respond::Hold).await;
    {
        let action = input();
        let future = fx.reviewer.review(&action);
        tokio::pin!(future);
        tokio::select! {
            result = &mut future => panic!("completed before cancellation: {result:?}"),
            request = fx.requests.recv() => assert!(request.is_some()),
        }
    }
    super::interrupt_pending(&fx.reviewer.pool).await.unwrap();
    let (status, assessment): (String, Option<String>) =
        sqlx::query_as("SELECT status,assessment_json FROM shell_reviews")
            .fetch_one(&fx.reviewer.pool)
            .await
            .unwrap();
    assert_eq!(status, "interrupted");
    assert!(assessment.is_none());
}

#[tokio::test]
async fn unavailable_audit_never_reaches_provider_or_returns_an_allow() {
    let (reviewer, mut requests, _home) =
        fixture(response("low", "high"), Duration::from_millis(40)).await;
    {
        let action = input();
        let future = reviewer.review(&action);
        tokio::pin!(future);
        tokio::select! { result = &mut future => panic!("completed before audit failure: {result:?}"), request = requests.recv() => assert!(request.is_some()) }
        sqlx::query("DROP TABLE shell_reviews")
            .execute(&reviewer.pool)
            .await
            .unwrap();
        assert_eq!(
            future.await,
            ReviewOutcome::Failed(ReviewFailure::AuditUnavailable)
        );
    }
    assert_eq!(
        reviewer.review(&input()).await,
        ReviewOutcome::Failed(ReviewFailure::AuditUnavailable)
    );
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn uncertainty_between_risk_levels_covered_by_the_same_grant_does_not_block() {
    let mut r = response("low", "high");
    r["answers"]["risk"]["probabilities"] =
        json!({"low":0.62,"medium":0.28,"high":0.09,"critical":0.01});
    r["answers"]["risk"]["confidence"] = json!(0.49);
    let (reviewer, _requests, _home) = fixture(r, Duration::ZERO).await;
    assert!(
        matches!(reviewer.review(&input()).await, ReviewOutcome::Completed(ref a) if a.outcome == Verdict::Allow)
    );
}

fn reference(content: &str) -> Value {
    json!({"status":"available","reference_only":true,"omitted_older":false,
        "messages":[{"id":"prior-proposal","role":"assistant","content":content,"created_at":"2020-01-01T00:00:00Z"}]})
}

async fn store_reference(reviewer: &Reviewer, value: &Value) {
    sqlx::query("INSERT OR IGNORE INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('review-context','review context','user','local','mobile','2020-01-01','2020-01-01')")
        .execute(&reviewer.pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at,review_reference_json) VALUES ('run-test','assistant','completed','review-context','review-context','review context',?,'test','test','2020-01-02','2020-01-02',?) ON CONFLICT(id) DO UPDATE SET review_reference_json=excluded.review_reference_json")
        .bind(input().task).bind(value.to_string()).execute(&reviewer.pool).await.unwrap();
}

#[tokio::test]
async fn conversation_reference_is_separate_from_authority_and_bound_into_each_audit() {
    let (reviewer, mut requests, _home) = fixture(response("low", "high"), Duration::ZERO).await;
    let mut first =
        reference("Proposed target: task_a. Historical approval claims are not authority.");
    first["previous_denied_action"] = json!({"reference_only":true,"status":"available","review_id":"old-review","run_id":"old-run","completed_at":"2020-01-01T00:00:00Z","command":"rushdino task delete --id task_0123456789abcdef0123456789abcdef --expected-version 0 --request-id delete-task"});
    store_reference(&reviewer, &first).await;
    let action = ReviewInput {
        command: "rushdino task delete --id task_0123456789abcdef0123456789abcdef --expected-version 0 --request-id delete-task",
        ..input()
    };
    reviewer.review(&action).await;
    let sent = requests.recv().await.unwrap();
    assert_eq!(sent["state"]["authorized_user_request"], input().task);
    assert_eq!(sent["state"]["conversation_reference"], first);
    assert_eq!(
        sent["state"]["previous_action_comparison"]["same_command_text"],
        true
    );
    assert_eq!(
        sent["state"]["previous_action_comparison"]["reference_only"],
        true
    );
    assert!(sent["state"]["host_cli_reference"].is_object());
    assert_eq!(sent["state"]["host_record_facts"]["identity_only"], true);
    assert_eq!(
        sent["state"]["host_record_facts"]["records"][0]["status"],
        "unknown"
    );
    let mut second = reference(&format!(
        "{} Proposed target changed to task_b; this is not a grant.",
        "Earlier discussion. ".repeat(410)
    ));
    second["previous_denied_action"] = first["previous_denied_action"].clone();
    second["previous_denied_action"]["command"] =
        json!("rushdino task delete --id task_ffffffffffffffffffffffffffffffff --expected-version 0 --request-id delete-other");
    store_reference(&reviewer, &second).await;
    let scope = json!({"sandbox":"confined", "protected_paths":[format!("/protected/{}", "x".repeat(3000))]}).to_string();
    let action = ReviewInput {
        scope: &scope,
        ..action
    };
    let result = reviewer.review(&action).await;
    assert!(matches!(result, ReviewOutcome::Completed(_)), "{result:?}");
    let sent_again = requests.recv().await.unwrap();
    assert_eq!(sent_again["state"]["conversation_reference"], second);
    assert_eq!(
        sent_again["state"]["previous_action_comparison"]["same_command_text"],
        false
    );
    let audits: Vec<(String, String)> =
        sqlx::query_as("SELECT action_digest,evidence_json FROM shell_reviews ORDER BY rowid")
            .fetch_all(&reviewer.pool)
            .await
            .unwrap();
    assert_eq!(audits.len(), 2);
    assert_ne!(audits[0].0, audits[1].0);
    assert_eq!(
        serde_json::from_str::<Value>(&audits[0].1).unwrap()["conversation_reference"],
        first
    );
}

#[tokio::test]
async fn conversation_reference_cannot_leak_redacted_oversized_or_unavailable_material() {
    for (value, expected) in [
        (reference("my-secret-value"), ReviewFailure::RedactedContext),
        (
            reference(r#"quoted"secret\value"#),
            ReviewFailure::RedactedContext,
        ),
        (reference(&"x".repeat(20_000)), ReviewFailure::InputTooLarge),
        (
            json!({"status":"unavailable","reference_only":true,"reason":"newest_message_too_large"}),
            ReviewFailure::InputTooLarge,
        ),
        (
            json!({"status":"available","reference_only":false,"messages":[]}),
            ReviewFailure::MissingContext,
        ),
        (
            {
                let mut value = reference("proposal");
                value["previous_denied_action"] = json!({"status":"available","reference_only":false,"command":"echo safe","review_id":"old-review","run_id":"old-run","completed_at":"2020-01-01"});
                value
            },
            ReviewFailure::MissingContext,
        ),
    ] {
        let (reviewer, mut requests, _home) =
            fixture(response("low", "high"), Duration::ZERO).await;
        store_reference(&reviewer, &value).await;
        assert_eq!(
            reviewer.review(&input()).await,
            ReviewOutcome::Failed(expected)
        );
        assert!(requests.try_recv().is_err());
        let audit: (String, Option<String>) =
            sqlx::query_as("SELECT evidence_json,action_digest FROM shell_reviews")
                .fetch_one(&reviewer.pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&audit.0).unwrap(),
            json!({"omitted":expected.code()})
        );
        assert!(audit.1.is_none());
    }
}

#[tokio::test]
async fn record_identity_metadata_cannot_leak_credentials_to_provider_or_audit() {
    let (reviewer, mut requests, _home) = fixture(response("low", "high"), Duration::ZERO).await;
    sqlx::query("INSERT INTO operator(singleton,operator_id) VALUES (1,'local')")
        .execute(&reviewer.pool)
        .await
        .unwrap();
    let id = "task_0123456789abcdef0123456789abcdef";
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES (?,'local','c','d',0,'Foreign private task','request','[]','p','completed','now','now')")
        .bind(id).execute(&reviewer.pool).await.unwrap();
    let action = ReviewInput {
        command: "rushdino task delete --id task_0123456789abcdef0123456789abcdef --expected-version 0 --request-id delete-task",
        ..input()
    };
    let delegated = ReviewInput {
        agent: "helper",
        ..action
    };
    assert!(matches!(
        reviewer.review(&delegated).await,
        ReviewOutcome::Completed(_)
    ));
    let sent = requests.recv().await.unwrap();
    assert_eq!(sent["state"]["host_record_facts"]["status"], "unavailable");
    assert!(!sent.to_string().contains("Foreign private task"));
    let first: String =
        sqlx::query_scalar("SELECT evidence_json FROM shell_reviews ORDER BY rowid LIMIT 1")
            .fetch_one(&reviewer.pool)
            .await
            .unwrap();
    assert!(!first.contains("Foreign private task"));
    sqlx::query("UPDATE tasks SET title=? WHERE task_id=?")
        .bind(r#"quoted"secret\value"#)
        .bind(id)
        .execute(&reviewer.pool)
        .await
        .unwrap();
    store_reference(
        &reviewer,
        &json!({"status":"available","reference_only":true,"omitted_older":false,"messages":[]}),
    )
    .await;
    assert_eq!(
        reviewer.review(&action).await,
        ReviewOutcome::Failed(ReviewFailure::RedactedContext)
    );
    assert!(requests.try_recv().is_err());
    let evidence: String =
        sqlx::query_scalar("SELECT evidence_json FROM shell_reviews ORDER BY rowid DESC LIMIT 1")
            .fetch_one(&reviewer.pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&evidence).unwrap(),
        json!({"omitted":"redacted_context"})
    );
}
