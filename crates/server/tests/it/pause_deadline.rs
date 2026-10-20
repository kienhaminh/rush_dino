//! A Workflow paused by the kill switch keeps its wall time.
//! Looping blocker scripts hold every dispatcher slot, so the schema 4 Workflow
//! started after them is executing with no attempt in flight when the switch
//! engages. The test backdates the paused Workflow's pause and deadline so that
//! the original deadline has passed with one hour of wall time left at pause,
//! waits until the deadline sweep fails a queued control Workflow, and checks the
//! paused Workflow is untouched. Resume must push the deadline to resume time
//! plus that hour, and a Workflow still executing past its deadline must fail
//! with `deadline_expired`.
//! Writes `$CARGO_TARGET_TMPDIR/pause_deadline_kill_switch.json`.
//!
//! Failure modes this guards:
//! - the deadline sweep fails paused Workflows;
//! - Resume keeps the original deadline, so the Workflow fails right after it resumes;
//! - Resume restarts the full wall time instead of the time left at pause;
//! - an executing Workflow past its deadline is no longer failed.
use crate::support::{
    server::{wait_until, write_artifact},
    tool_llm::ToolHarness,
    two_part_workflow::{enable_scripts, slot_blocker_graph, workflow_graph, DISPATCH_SLOTS},
};

use std::{path::Path, time::Duration};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

const LEFT_AT_PAUSE: i64 = 3_600;

struct Harness {
    h: ToolHarness,
    project: String,
}

async fn start(home: &Path) -> Harness {
    let h = ToolHarness::start(home, enable_scripts).await;
    let (project, _) = h.create_project("Deadlines").await;
    Harness { h, project }
}

impl Harness {
    async fn create(&self, graph: Value) -> String {
        let created = self
            .h
            .api
            .post(
                "/api/workflows",
                json!({"commandId": format!("create-{}", uuid::Uuid::new_v4()), "expectedVersion": 0, "projectId": self.project, "graph": graph}),
            )
            .await;
        created["workflowId"]
            .as_str()
            .unwrap_or_else(|| panic!("workflow id: {created}"))
            .to_owned()
    }

    /// Starts the blockers and waits until they hold every dispatcher slot.
    async fn fill_slots(&self) -> String {
        let blocker = self.create(slot_blocker_graph()).await;
        self.command(&blocker, "start").await;
        wait_until("the blockers to hold every slot", || async {
            let detail = self.workflow(&blocker).await;
            let running = detail["attempts"].as_array().map_or(0, |attempts| {
                attempts
                    .iter()
                    .filter(|attempt| attempt["status"] == "running")
                    .count()
            });
            (running == DISPATCH_SLOTS).then_some(())
        })
        .await;
        blocker
    }

    async fn workflow(&self, workflow: &str) -> Value {
        self.h.api.get(&format!("/api/workflows/{workflow}")).await
    }

    async fn command(&self, workflow: &str, action: &str) -> Value {
        let version = self.workflow(workflow).await["workflowVersion"].clone();
        self.h
            .api
            .send(
                reqwest::Method::POST,
                &format!("/api/workflows/{workflow}/commands"),
                json!({"action": action, "commandId": format!("{action}-{workflow}-{version}"), "expectedVersion": version}),
            )
            .await
    }

    async fn wait(&self, workflow: &str, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        for _ in 0..300 {
            last = self.workflow(workflow).await;
            if done(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("workflow never reached {what}: {last}")
    }

    async fn wait_state(&self, workflow: &str, state: &str, reason: &str) -> Value {
        self.wait(workflow, &format!("{state}/{reason}"), |p| {
            p["state"] == state && p["reason"] == reason
        })
        .await
    }

    async fn set_times(
        &self,
        workflow: &str,
        deadline: DateTime<Utc>,
        paused: Option<DateTime<Utc>>,
    ) {
        sqlx::query("UPDATE works SET deadline_at=?, paused_at=? WHERE work_id=?")
            .bind(stamp(deadline))
            .bind(paused.map(stamp))
            .bind(workflow)
            .execute(self.h.state.pool().as_ref())
            .await
            .expect("backdate workflow");
    }

    /// Moves the paused Workflow's original deadline into the past with an hour left
    /// at pause, then waits until the sweep fails the queued control Workflow.
    async fn pass_deadline_while_paused(&self, paused: &str, control: &str) -> Value {
        let now = Utc::now();
        self.set_times(
            paused,
            now - chrono::Duration::seconds(LEFT_AT_PAUSE),
            Some(now - chrono::Duration::seconds(2 * LEFT_AT_PAUSE)),
        )
        .await;
        self.set_times(control, now - chrono::Duration::seconds(1), None)
            .await;
        let control = self.wait_state(control, "failed", "deadline_expired").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        control
    }
}

fn stamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn date(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().unwrap_or_else(|| panic!("date: {value}")))
        .expect("RFC 3339 date")
        .with_timezone(&Utc)
}

fn assert_left_after(workflow: &Value, resumed_at: DateTime<Utc>, slack_ms: i64) {
    let left = (date(&workflow["deadlineAt"]) - resumed_at).num_milliseconds();
    assert!(
        (left - LEFT_AT_PAUSE * 1_000).abs() <= slack_ms,
        "deadline is {left} ms after resume, expected {LEFT_AT_PAUSE} s: {workflow}"
    );
    assert!(workflow["pausedAt"].is_null(), "{workflow}");
}

#[tokio::test]
async fn kill_switch_paused_plan_keeps_its_wall_time_until_release() {
    let home = tempfile::tempdir().expect("temp home");
    let h = start(home.path()).await;

    let control = h.create(workflow_graph()).await;
    let workflow = h.create(workflow_graph()).await;
    let blocker = h.fill_slots().await;
    h.command(&workflow, "start").await;
    let queued = h.workflow(&workflow).await;
    assert_eq!(queued["state"], "executing", "{queued}");
    assert_eq!(queued["attempts"], json!([]), "{queued}");
    h.h.api
        .send(
            reqwest::Method::POST,
            "/api/system/kill-switch",
            json!({"engaged": true}),
        )
        .await;
    let paused = h
        .wait_state(&workflow, "waiting_for_input", "kill_switch")
        .await;
    assert!(paused["pausedAt"].is_string(), "{paused}");
    let blocker = h
        .wait_state(&blocker, "unknown", "node_outcome_unknown")
        .await;

    let control = h.pass_deadline_while_paused(&workflow, &control).await;
    let still_paused = h.workflow(&workflow).await;
    assert_eq!(still_paused["state"], "waiting_for_input", "{still_paused}");
    assert_eq!(still_paused["reason"], "kill_switch", "{still_paused}");

    let before_release = Utc::now();
    h.h.api
        .send(
            reqwest::Method::POST,
            "/api/system/kill-switch",
            json!({"engaged": false}),
        )
        .await;
    let after_release = Utc::now();
    let resumed = h
        .wait(&workflow, "resumed", |p| p["state"] != "waiting_for_input")
        .await;
    let release_ms = (after_release - before_release).num_milliseconds();
    assert_left_after(
        &resumed,
        before_release + chrono::Duration::milliseconds(release_ms / 2),
        release_ms / 2 + 5,
    );
    let completed = h
        .wait_state(&workflow, "completed", "criteria_verified")
        .await;

    write_artifact(
        "pause_deadline_kill_switch.json",
        &json!({
            "paused": {"state": paused["state"], "reason": paused["reason"], "pausedAt": paused["pausedAt"], "deadlineAt": paused["deadlineAt"]},
            "blocker": {"state": blocker["state"], "reason": blocker["reason"]},
            "control": {"state": control["state"], "reason": control["reason"]},
            "pastOriginalDeadline": {"state": still_paused["state"], "reason": still_paused["reason"], "deadlineAt": still_paused["deadlineAt"]},
            "releasedBetween": [stamp(before_release), stamp(after_release)],
            "resumedDeadlineAt": resumed["deadlineAt"],
            "leftAtPauseSeconds": LEFT_AT_PAUSE,
            "completed": {"state": completed["state"], "reason": completed["reason"]},
        }),
    );
}
