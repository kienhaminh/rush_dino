//! The scheduler dreams one scope at a time: every due Project dream finishes, in Project
//! order, before the next starts, and the global dream starts after the last of them
//! (ADR 0035, #318).
//!
//! Failure scenarios this E2E guards:
//! - the scheduler starts every due dream at once, so dreams overlap and the global dream
//!   misses what the Project dreams of that night raise;
//! - the global dream starts before a Project dream;
//! - a due scope is not dreamed by the scheduler.
//!
//! The scheduler ticks once a minute, so this test waits for its first tick. Writes
//! `$CARGO_TARGET_TMPDIR/dreaming_schedule.json`.
use std::time::Duration;

use chrono::{DateTime, Timelike};
use serde_json::{json, Value};

use crate::support::dreaming::{noul, DreamEnv};

/// How long Jev takes to judge a follow-up, so each dream visibly lasts.
const JUDGING: Duration = Duration::from_millis(500);

/// The scope's scheduled dreams, oldest first.
async fn scheduled(env: &DreamEnv, scope: &str) -> Vec<Value> {
    let listed = env.api().get(&format!("/api/dreams?scope={scope}")).await;
    let mut runs: Vec<Value> = listed["runs"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|run| run["trigger"] == "schedule")
        .collect();
    runs.reverse();
    runs
}

fn at(run: &Value, field: &str) -> DateTime<chrono::FixedOffset> {
    DateTime::parse_from_rfc3339(run[field].as_str().unwrap_or_default())
        .unwrap_or_else(|_| panic!("{field} of {run}"))
}

#[tokio::test]
async fn scheduled_dreams_run_one_at_a_time_projects_first() {
    let home = tempfile::tempdir().expect("temp home");
    let hour = chrono::Local::now().hour();
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.scheduled = true;
        config.dreaming.idle_minutes = 0;
        config.dreaming.window_start_hour = hour;
        config.dreaming.window_end_hour = (hour + 2) % 24;
    })
    .await;
    env.jev.answer_with(|name, _, _| {
        (name == "feedback").then(|| {
            std::thread::sleep(JUDGING);
            noul(0.05)
        })
    });
    let alpha = env.create_project("alpha").await;
    let beta = env.create_project("beta").await;
    for message in ["Hello", "Actually, keep it short."] {
        env.say(message, "Sure.").await;
        env.say_to(&alpha, message, "Sure.").await;
        env.say_to(&beta, message, "Sure.").await;
    }

    let mut order = Vec::new();
    for _ in 0..180 {
        let global = scheduled(&env, "global").await;
        if global.first().is_some_and(|run| run["status"] != "running") {
            for scope in [alpha.as_str(), beta.as_str(), "global"] {
                let runs = scheduled(&env, scope).await;
                assert_eq!(runs.len(), 1, "one scheduled dream of {scope}: {runs:#?}");
                order.push(runs[0].clone());
            }
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert_eq!(order.len(), 3, "the scheduler dreamed every scope");
    for run in &order {
        assert_eq!(run["status"], "completed", "{run}");
    }
    for pair in order.windows(2) {
        assert!(
            at(&pair[1], "startedAt") >= at(&pair[0], "finishedAt"),
            "{} started before {} finished: {pair:#?}",
            pair[1]["scope"],
            pair[0]["scope"]
        );
    }
    crate::support::server::write_artifact("dreaming_schedule.json", &json!({"dreams": order}));
}
