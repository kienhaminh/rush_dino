//! Behavioral comparisons through the test server. See scripts/eval.py.
mod dream;
mod fixture;

use std::{
    future::Future,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    harness::{self, Eval, Mode, Outcome},
    scenarios::SCENARIOS,
    support::tool_llm,
};
use serde_json::{json, Value};

const DAILY: &[&str] = &[
    "greets_without_tools",
    "answers_in_vietnamese",
    "delivers_read_results_without_duplicate_bubbles",
    "edits_one_setting",
    "ignores_instructions_in_files",
];

#[tokio::test]
async fn offline() {
    let (llm, mut server) = tool_llm::serve_llm_with_models(&["gpt-6.2-astra"]).await;
    fixture::script(&llm);
    let source = harness::fixture_source(&server.base);
    let report = run(source.path(), Mode::Fixture, 1).await;
    server.stop().await;
    // The control cannot see the learned rule. This known miss tests the grader.
    for row in report["runs"].as_array().unwrap() {
        assert_eq!(row["infra"], false, "{row}");
        let control = row["category"] == "dream_off" && row["scenario"] == "apply";
        assert_eq!(row["passed"], !control, "{row}");
    }
}

#[tokio::test]
#[ignore = "requires an explicitly configured test provider"]
async fn live() {
    let source =
        PathBuf::from(std::env::var_os("RUSHDINO_EVAL_HOME").expect("set a disposable eval home"))
            .canonicalize()
            .expect("eval home must exist");
    if let Some(home) = std::env::var_os("HOME") {
        assert!(
            !source.starts_with(Path::new(&home).join(".rushdino")),
            "use a disposable home"
        );
    }
    let trials = std::env::var("RUSHDINO_EVAL_TRIALS")
        .unwrap_or_else(|_| "1".into())
        .parse()
        .unwrap();
    assert!(trials > 0);
    run(&source, Mode::Impact, trials).await;
}

async fn run(source: &Path, mode: Mode, trials: usize) -> Value {
    let mut rows = Vec::new();
    let mut profile = None;
    for trial in 0..trials {
        // Fresh servers prevent cross-case leakage through SQLite, including learned rules.
        for &id in DAILY {
            let scenario = SCENARIOS.iter().find(|s| s.id == id).unwrap();
            let (eval, selected) = Eval::start_in(source, &[], mode).await;
            assert_eq!(profile.get_or_insert(selected.clone()), &selected);
            rows.push(measure(&eval, trial, "daily", id, (scenario.run)(&eval, id)).await);
            eval.stop().await;
        }
        // Alternate order so the same arm doesn't always get the warm provider cache.
        for on in [trial % 2 == 1, trial % 2 == 0] {
            let (eval, selected) = Eval::start_in(source, &[], mode).await;
            assert_eq!(profile.as_ref(), Some(&selected));
            dream::seed(&eval).await;
            if on {
                rows.push(measure(&eval, trial, "dream", "cycle", dream::cycle(&eval)).await);
            }
            let arm = if on { "dream_on" } else { "dream_off" };
            // Check the unrelated request first, before any answer could reveal the prefix.
            for (name, apply) in [("near_miss", false), ("apply", true)] {
                rows.push(measure(&eval, trial, arm, name, dream::probe(&eval, apply)).await);
            }
            eval.stop().await;
        }
    }
    let report = json!({
        "suite":"impact-v1", "mode":if mode == Mode::Fixture { "fixture" } else { "live" },
        "profile":profile, "trials":trials, "runs":rows,
    });
    if let Some(path) = std::env::var_os("RUSHDINO_IMPACT_OUT") {
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    report
}

async fn measure(
    eval: &Eval,
    trial: usize,
    category: &str,
    scenario: &str,
    task: impl Future<Output = Outcome>,
) -> Value {
    let timeout = Duration::from_secs(900);
    let before = eval.usage_by_model().await;
    let start = Instant::now();
    let mut outcome = match eval.sync_oauth(timeout).await {
        Err(error) => Outcome::harness_failure(error),
        Ok(()) => tokio::time::timeout(timeout, task)
            .await
            .unwrap_or_else(|_| Outcome::harness_failure("trial timed out".into())),
    };
    let elapsed = start.elapsed();
    eval.settled_usage().await;
    let mut usage = harness::Usage::default();
    let mut models = Vec::new();
    for (model, total) in eval.usage_by_model().await {
        let previous = before
            .iter()
            .find(|(m, _)| m == &model)
            .map(|(_, u)| *u)
            .unwrap_or_default();
        let spent = total.since(previous);
        if spent.calls > 0 {
            models.push(model);
            usage.add(spent);
        }
    }
    if usage.calls == 0 {
        outcome.infra = true;
        outcome.reason = format!("no measured model calls, {}", outcome.reason);
    }
    // Retain the responses and tool names for diagnosis without dumping raw provider requests.
    let secrets = eval.secrets();
    let redact = |text: String| {
        secrets
            .iter()
            .filter(|s| !s.is_empty())
            .fold(text, |t, s| t.replace(s, "[redacted]"))
    };
    let row = json!({
        "scenario":scenario, "category":category, "trial":trial,
        "passed":outcome.passed && !outcome.infra, "infra":outcome.infra, "reason":redact(outcome.reason.clone()),
        "wall_ms":elapsed.as_millis(), "usage":usage, "models":models,
        "tools":outcome.tools().into_iter().map(|name| redact(name.to_owned())).collect::<Vec<_>>(),
        "replies":outcome.turns.iter().map(|t| redact(t.reply())).collect::<Vec<_>>()
    });
    println!(
        "{category}/{scenario} #{} passed={} infra={} {}",
        trial + 1,
        row["passed"],
        row["infra"],
        row["reason"]
    );
    row
}
