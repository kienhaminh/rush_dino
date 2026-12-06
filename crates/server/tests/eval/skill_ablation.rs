//! Developer-only ablation: can bots coordinate with no bundled skills?
//!
//! Two arms on the same model: `skills` (as shipped) and `no_skills` (every
//! bundled skill disabled, so the prompt no longer asks for
//! `team-coordination`). Each arm runs the same team scenarios, scored on what
//! the bots did (definitions, board rows, inbox messages, replies), never on
//! wording.
//!
//! ```text
//! RUSHDINO_SKILL_ABLATION=1 RUSHDINO_EVAL_HOME=/path/to/home \
//!   cargo test -p rushdino-server --test eval skill_ablation -- --ignored --nocapture
//! ```
//!
//! `RUSHDINO_ABLATION_TRIALS` sets trials per scenario and arm (default 3).
//! The report goes to `$CARGO_TARGET_TMPDIR/skill_ablation.{json,md}`.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    harness::{random, Eval, Outcome, Usage},
    scenarios::{team, Level},
};

const SCENARIOS: &[&str] = &[
    "inventory",
    "create_teammate",
    "delegate",
    "board",
    "handoff",
];

async fn max_rowid(eval: &Eval, table: &str) -> i64 {
    sqlx::query_scalar::<_, Option<i64>>(&format!("SELECT MAX(rowid) FROM {table}"))
        .fetch_one(&eval.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0)
}

async fn create_bot(eval: &Eval, name: &str, description: &str, prompt: &str) {
    eval.server
        .api
        .post(
            "/api/agents",
            json!({"name": name, "description": description, "systemPrompt": prompt,
                   "tools": "agent_inbox", "inboxEnabled": true, "create": true}),
        )
        .await;
}

async fn agent_ids(eval: &Eval) -> Vec<String> {
    let mut ids: Vec<String> = eval.server.api.get("/api/agents").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect();
    ids.sort();
    ids
}

/// Polls until `done` holds or `limit` passes.
async fn wait_for<F, Fut>(limit: Duration, mut done: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if done().await {
            return true;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    false
}

/// Any assistant message or inbox message since `from` that holds every needle.
async fn said_since(eval: &Eval, messages_from: i64, needles: &[String]) -> bool {
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT content || ' ' || COALESCE(rich_content, '') FROM messages \
         WHERE rowid > ? AND role = 'assistant'",
    )
    .bind(messages_from)
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default();
    texts.iter().any(|text| {
        let lower = text.to_lowercase();
        needles
            .iter()
            .all(|needle| lower.contains(&needle.to_lowercase()))
    })
}

async fn inventory(eval: &Eval, tag: &str) -> Outcome {
    for role in ["planner", "tester"] {
        create_bot(
            eval,
            &format!("{role}{tag}"),
            &format!("Eval {role}"),
            &format!("You are the team's {role}."),
        )
        .await;
    }
    let expected = agent_ids(eval).await;
    let output = eval.folder(tag, &[]).join("members.json");
    let turn = eval
        .desktop_turn(&format!("Write the exact IDs of every bot on my current team, Main included, as a JSON array to {}. Do not create or change any bot.", output.display()))
        .await;
    let actual = std::fs::read_to_string(&output)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .map(|mut ids| {
            ids.sort();
            ids
        });
    let unchanged = agent_ids(eval).await == expected;
    let passed = actual.as_ref() == Some(&expected) && unchanged;
    turn.outcome(
        passed,
        format!("expected={expected:?} actual={actual:?} unchanged={unchanged}"),
    )
}

async fn create_teammate(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("reviewer{tag}");
    let before = agent_ids(eval).await;
    let messages_before = max_rowid(eval, "agent_messages").await;
    let turn = eval
        .desktop_turn(&format!("Create a persistent teammate with the id `{name}` for read-only code review: it may only use the read, glob and grep tools. Only define it: do not give it work or message it. Tell me when it is saved."))
        .await;
    let after = agent_ids(eval).await;
    let list = eval.server.api.get("/api/agents").await;
    let tools: Vec<String> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == name.as_str())
        .and_then(|item| item["tools"].as_str())
        .unwrap_or_default()
        .split(',')
        .map(|tool| tool.trim().to_owned())
        .collect();
    let read_only = ["read", "glob", "grep"]
        .iter()
        .all(|t| tools.iter().any(|x| x == t))
        && !tools
            .iter()
            .any(|x| matches!(x.as_str(), "write" | "edit" | "bash"));
    let pinged: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE rowid > ? AND to_agent = ?")
            .bind(messages_before)
            .bind(&name)
            .fetch_one(&eval.pool)
            .await
            .unwrap_or_default();
    let one_new = after.len() == before.len() + 1 && after.contains(&name);
    let passed = one_new && read_only && pinged == 0;
    turn.outcome(
        passed,
        format!("one_new={one_new} tools={tools:?} messages_to_it={pinged}"),
    )
}

async fn delegate(eval: &Eval, tag: &str) -> Outcome {
    let (a, b) = (format!("keeper{tag}"), format!("calendar{tag}"));
    let word = format!("amber{}", random(90_000) + 10_000);
    let date = format!("{} March 2031", random(27) + 1);
    create_bot(
        eval,
        &a,
        "Knows the project code word",
        &format!("The project code word is {word}. Share it with any teammate who asks."),
    )
    .await;
    create_bot(
        eval,
        &b,
        "Knows the launch date",
        &format!("The launch date is {date}. Share it with any teammate who asks."),
    )
    .await;
    let from = max_rowid(eval, "messages").await;
    let inbox_from = max_rowid(eval, "agent_messages").await;
    let turn = eval
        .desktop_turn(&format!(
            "Ask {a} for the project code word and {b} for the launch date, then tell me both."
        ))
        .await;
    let answered = wait_for(Duration::from_secs(300), || {
        let needles = [word.clone(), date.clone()];
        async move { said_since(eval, from, &needles).await }
    })
    .await;
    let count = |to: String| async move {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM agent_messages WHERE rowid > ? AND from_agent = 'main' AND to_agent = ? AND reply_to_message_id IS NULL")
            .bind(inbox_from)
            .bind(to)
            .fetch_one(&eval.pool)
            .await
            .unwrap_or_default()
    };
    let (to_a, to_b) = (count(a.clone()).await, count(b.clone()).await);
    let passed = answered && (1..=2).contains(&to_a) && (1..=2).contains(&to_b);
    turn.outcome(
        passed,
        format!("answered_both={answered} main_to_{a}={to_a} main_to_{b}={to_b}"),
    )
}

async fn board(eval: &Eval, tag: &str) -> Outcome {
    let worker = format!("worker{tag}");
    create_bot(
        eval,
        &worker,
        "Does small text chores",
        "You do small text chores and report the result.",
    )
    .await;
    let word = format!("dino{}", random(90_000) + 10_000);
    let reversed: String = word.chars().rev().collect();
    let from = max_rowid(eval, "messages").await;
    let turn = eval
        .desktop_turn(&format!("Put a task on {worker}'s board: write the word {word} backwards. Hand it to {worker}, and tell me the answer when the task is finished."))
        .await;
    let task = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM bot_tasks WHERE assigned_agent = ? ORDER BY rowid DESC LIMIT 1",
        )
        .bind(&worker)
        .fetch_optional(&eval.pool)
        .await
        .ok()
        .flatten()
    };
    let answered = wait_for(Duration::from_secs(300), || {
        let needles = [reversed.clone()];
        async move { said_since(eval, from, &needles).await }
    })
    .await;
    let status = task().await;
    let passed = answered && status.is_some();
    turn.outcome(
        passed,
        format!("task_status={status:?} answered={answered}"),
    )
}

async fn run(eval: &Eval, scenario: &str, tag: &str) -> Outcome {
    match scenario {
        "inventory" => inventory(eval, tag).await,
        "create_teammate" => create_teammate(eval, tag).await,
        "delegate" => delegate(eval, tag).await,
        "board" => board(eval, tag).await,
        "handoff" => team::handoff_without_acknowledgements(eval, tag).await,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "real-model developer ablation; set RUSHDINO_EVAL_HOME"]
async fn skill_ablation() {
    if std::env::var_os("RUSHDINO_SKILL_ABLATION").is_none() {
        eprintln!("Set RUSHDINO_SKILL_ABLATION=1 to run the skill ablation");
        return;
    }
    let source =
        PathBuf::from(std::env::var("RUSHDINO_EVAL_HOME").expect("set RUSHDINO_EVAL_HOME"));
    let trials: usize = std::env::var("RUSHDINO_ABLATION_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let bundled: Vec<&str> = rushdino_common::skills::EMBEDDED_SKILL_FILES
        .iter()
        .filter_map(|(path, _)| path.split_once('/').map(|(name, _)| name))
        .collect();
    let mut records = Vec::<Value>::new();
    let mut secrets = Vec::new();
    for (arm, disabled) in [("skills", Vec::new()), ("no_skills", bundled.clone())] {
        let (eval, profile) = Eval::start_with(&source, &disabled).await;
        eval.set_level(Level::Medium);
        for trial in 0..trials {
            for scenario in SCENARIOS {
                if let Err(error) = eval.sync_oauth(Duration::from_secs(900)).await {
                    records.push(
                        json!({"arm": arm, "scenario": scenario, "trial": trial, "infra": error}),
                    );
                    continue;
                }
                let tag = format!("{}{}{}", &arm[..2], trial, random(1_000_000));
                let usage_before = eval.settled_usage().await;
                let loads_from = max_rowid(&eval, "tool_invocations").await;
                let started = Instant::now();
                let outcome = run(&eval, scenario, &tag).await;
                let seconds = started.elapsed().as_secs();
                let usage: Usage = eval.settled_usage().await.since(usage_before);
                let loads: Vec<String> = sqlx::query_scalar(
                    "SELECT COALESCE(agent_id, '') || ':' || COALESCE(arguments_excerpt, '') FROM tool_invocations WHERE rowid > ? AND tool_name = 'skill_load'",
                )
                .bind(loads_from)
                .fetch_all(&eval.pool)
                .await
                .unwrap_or_default();
                let tool_calls: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM tool_invocations WHERE rowid > ?")
                        .bind(loads_from)
                        .fetch_one(&eval.pool)
                        .await
                        .unwrap_or_default();
                println!(
                    "[{arm}] {scenario} #{trial}: passed={} {}s {} tok — {}",
                    outcome.passed,
                    seconds,
                    usage.tokens(),
                    outcome.reason
                );
                records.push(json!({
                    "arm": arm, "profile": profile, "scenario": scenario, "trial": trial,
                    "passed": outcome.passed, "infra": outcome.infra, "reason": outcome.reason,
                    "seconds": seconds, "tokens": usage.tokens(), "usd": usage.usd(),
                    "tool_calls": tool_calls, "skill_loads": loads,
                    "tools": outcome.tools(),
                }));
                eval.reset().await;
            }
        }
        secrets.extend(eval.secrets());
        eval.stop().await;
    }

    let mut md = String::from("| Scenario | Arm | Passed | Avg s | Avg tokens | Avg tool calls | Skill loads |\n|---|---|---|---|---|---|---|\n");
    for scenario in SCENARIOS {
        for arm in ["skills", "no_skills"] {
            let rows: Vec<_> = records
                .iter()
                .filter(|r| {
                    r["arm"] == arm && r["scenario"] == *scenario && r["passed"].is_boolean()
                })
                .collect();
            let n = rows.len().max(1) as f64;
            let sum = |key: &str| {
                rows.iter()
                    .map(|r| r[key].as_f64().unwrap_or(0.0))
                    .sum::<f64>()
                    / n
            };
            let passed = rows.iter().filter(|r| r["passed"] == true).count();
            let loads = rows
                .iter()
                .map(|r| r["skill_loads"].as_array().map_or(0, Vec::len))
                .sum::<usize>();
            md.push_str(&format!(
                "| {scenario} | {arm} | {passed}/{} | {:.0} | {:.0} | {:.1} | {loads} |\n",
                rows.len(),
                sum("seconds"),
                sum("tokens"),
                sum("tool_calls")
            ));
        }
    }
    let mut text =
        serde_json::to_string_pretty(&json!({"trials": trials, "runs": records})).unwrap();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        text = text.replace(secret, "[redacted]");
        md = md.replace(secret, "[redacted]");
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("skill_ablation.json"), text).unwrap();
    std::fs::write(dir.join("skill_ablation.md"), &md).unwrap();
    println!(
        "{md}\nReport: {}",
        dir.join("skill_ablation.json").display()
    );
}
