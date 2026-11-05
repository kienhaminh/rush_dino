//! Main-agent evals against a real model, reported as a scorecard of pass
//! rate, wall time, tokens and cost per level, capability and scenario.
//!
//! Each scenario is scored on what the agent did (files on disk, rows in the
//! database, Workflow and Task states, what it streamed), never on its
//! wording. The docs scenarios also check every path, command and quote in
//! the document against its sources, then a Claude judge scores it on a
//! rubric. The suite needs a provider configuration, so it is ignored by default:
//!
//! ```text
//! RUSHDINO_EVAL_HOME=/path/to/home cargo test -p rushdino-server --test eval -- --ignored --nocapture
//! ```
//!
//! `RUSHDINO_EVAL_HOME` holds the `config.toml` and `credentials.toml` to copy
//! into disposable homes; the source home is never written. The chat profile
//! is `RUSHDINO_EVAL_PROFILE` (id or name), else the "OpenAI Codex" profile,
//! else the home's chat choice; it runs `RUSHDINO_EVAL_MODEL`, else the model
//! the home chose for it in chat. The judge uses the "Claude API Key" profile
//! (`RUSHDINO_EVAL_JUDGE_PROFILE`, model `RUSHDINO_EVAL_JUDGE_MODEL`). An OAuth
//! profile's copies get its access token but never its refresh token: only
//! the source home's server refreshes it, and each trial starts with the
//! source's current token, valid for a whole trial or the trial is not run.
//! Calls through OAuth are billed to the subscription; the scorecard still
//! prices them at the model's API rate where it has one.
//! Other settings:
//!
//! - `RUSHDINO_EVAL_TRIALS`: trials per scenario (default 1).
//! - `RUSHDINO_EVAL_SHARDS`: servers running trials side by side (default 3).
//! - `RUSHDINO_EVAL_ONLY` / `RUSHDINO_EVAL_CATEGORY` / `RUSHDINO_EVAL_LEVEL`:
//!   comma-separated scenario ids, categories, or levels (easy, medium, hard).
//! - `RUSHDINO_EVAL_REQUIRE_ALL=1`: fail unless every scenario passes a
//!   majority of trials. Otherwise only provider or harness failures fail.
//!
//! The scorecard goes to `$CARGO_TARGET_TMPDIR/main_agent_eval.md` and the
//! transcripts to `main_agent_eval.json`. Cost leaves out models without a price.
//! The separate handoff skill pilot runs with `RUSHDINO_SKILL_PILOT=1 cargo test
//! -p rushdino-server --test eval handoff_skill_pilot -- --ignored --nocapture` and writes
//! `handoff_skill_pilot.json`; it never changes an installed skill.

#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;

mod claims;
mod fixtures;
mod harness;
mod judge;
mod oauth;
mod reviewer;
mod scenarios;
mod skill_pilot;

use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use futures::FutureExt;
use harness::{Eval, Outcome, Usage};
use scenarios::{Level, Scenario, SCENARIOS};
use serde_json::json;

/// A trial still running after this long fails.
fn trial_timeout(level: Level) -> Duration {
    match level {
        Level::Hard => Duration::from_secs(1200),
        Level::Easy | Level::Medium => Duration::from_secs(900),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs a real model; set RUSHDINO_EVAL_HOME"]
async fn main_agent() {
    let source = PathBuf::from(
        std::env::var("RUSHDINO_EVAL_HOME")
            .expect("RUSHDINO_EVAL_HOME must name a home with config.toml and credentials.toml"),
    );
    let real_home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rushdino"));
    assert!(
        real_home.and_then(|home| home.canonicalize().ok()) != source.canonicalize().ok(),
        "RUSHDINO_EVAL_HOME must be a copy, never ~/.rushdino"
    );
    let number = |name: &str, default: usize| {
        std::env::var(name)
            .ok()
            .map(|value| {
                value
                    .parse()
                    .unwrap_or_else(|_| panic!("{name} is a number"))
            })
            .unwrap_or(default)
    };
    let trials = number("RUSHDINO_EVAL_TRIALS", 1);
    let list = |name: &str| {
        std::env::var(name).ok().map(|value| {
            value
                .split(',')
                .map(str::trim)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    };
    let (only, categories, levels) = (
        list("RUSHDINO_EVAL_ONLY"),
        list("RUSHDINO_EVAL_CATEGORY"),
        list("RUSHDINO_EVAL_LEVEL"),
    );
    let selected: Vec<&Scenario> = SCENARIOS
        .iter()
        .filter(|s| {
            only.as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == s.id))
        })
        .filter(|s| {
            categories
                .as_ref()
                .is_none_or(|names| names.iter().any(|name| name == s.category))
        })
        .filter(|s| {
            levels
                .as_ref()
                .is_none_or(|names| names.iter().any(|name| name == s.level.name()))
        })
        .collect();
    assert!(!selected.is_empty(), "no scenario matches the filters");
    // Trial-major order: every scenario gets its first trial before any gets a second.
    let jobs: VecDeque<(&Scenario, usize)> = (0..trials)
        .flat_map(|trial| selected.iter().map(move |scenario| (*scenario, trial)))
        .collect();
    let shards = number("RUSHDINO_EVAL_SHARDS", 3).clamp(1, jobs.len());
    let queue = Mutex::new(jobs);

    let started = Instant::now();
    let results =
        futures::future::join_all((0..shards).map(|shard| run_shard(&source, shard, &queue))).await;
    let wall = started.elapsed();

    let mut profile = String::new();
    let mut records = Vec::new();
    let mut by_model: BTreeMap<String, Usage> = BTreeMap::new();
    let mut secrets = Vec::new();
    for (name, shard_records, models, shard_secrets) in results {
        profile = name;
        secrets.extend(shard_secrets);
        records.extend(shard_records);
        for (model, usage) in models {
            by_model.entry(model).or_default().add(usage);
        }
    }
    records.sort_by_key(|a| (a.index, a.trial));
    // A credential the agent printed stays out of the files and the log.
    let redact = |text: String| {
        secrets.iter().fold(text, |text, secret| {
            text.replace(secret.as_str(), "[redacted]")
        })
    };
    let scorecard = redact(scorecard(
        &profile, trials, shards, wall, &records, &by_model,
    ));
    println!("\n{scorecard}");
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(tmp.join("main_agent_eval.md"), &scorecard).expect("write scorecard");
    let transcripts = json!({
            "profile": profile,
            "trials": trials,
            "shards": shards,
            "wall_ms": wall.as_millis() as u64,
            "models": by_model,
            "runs": records.iter().map(Record::to_json).collect::<Vec<_>>(),
    });
    std::fs::write(
        tmp.join("main_agent_eval.json"),
        redact(serde_json::to_string_pretty(&transcripts).unwrap()),
    )
    .expect("write transcripts");

    let infra: Vec<String> = records
        .iter()
        .filter(|record| record.outcome.infra)
        .map(|record| format!("{} #{}: {}", record.id, record.trial, record.outcome.reason))
        .collect();
    assert!(infra.is_empty(), "provider or harness failures: {infra:#?}");
    if std::env::var_os("RUSHDINO_EVAL_REQUIRE_ALL").is_some() {
        let below: Vec<String> = summaries(&records)
            .iter()
            .filter(|s| s.passed * 2 <= s.trials)
            .map(|s| format!("{} {}/{}", s.id, s.passed, s.trials))
            .collect();
        assert!(below.is_empty(), "scenarios below majority: {below:?}");
    }
}

struct Record {
    index: usize,
    id: &'static str,
    category: &'static str,
    level: Level,
    workflow: bool,
    trial: usize,
    attempts: usize,
    wall: Duration,
    usage: Usage,
    outcome: Outcome,
}

impl Record {
    fn to_json(&self) -> serde_json::Value {
        let mut value = self.outcome.to_json();
        value["scenario"] = json!(self.id);
        value["category"] = json!(self.category);
        value["level"] = json!(self.level.name());
        value["workflow"] = json!(self.workflow);
        value["trial"] = json!(self.trial);
        value["attempts"] = json!(self.attempts);
        value["wall_ms"] = json!(self.wall.as_millis() as u64);
        value["usage"] = json!(self.usage);
        value
    }
}

/// Starts one server and runs trials from `queue` until it is empty; returns
/// the profile, the records, the shard's usage per model, and its credentials.
async fn run_shard(
    source: &Path,
    shard: usize,
    queue: &Mutex<VecDeque<(&Scenario, usize)>>,
) -> (String, Vec<Record>, Vec<(String, Usage)>, Vec<String>) {
    let (eval, profile) = Eval::start(source).await;
    let mut records = Vec::new();
    let mut usage = eval.settled_usage().await;
    loop {
        let Some((scenario, trial)) = queue.lock().unwrap().pop_front() else {
            break;
        };
        let index = SCENARIOS
            .iter()
            .position(|s| s.id == scenario.id)
            .unwrap_or_default();
        let mut attempts = 0;
        let (outcome, wall, spent) = loop {
            attempts += 1;
            let tag = format!("{}-{trial}-{attempts}", scenario.id);
            let started = Instant::now();
            eval.set_level(scenario.level);
            let run = AssertUnwindSafe((scenario.run)(&eval, &tag)).catch_unwind();
            let timeout = trial_timeout(scenario.level);
            let synced = eval.sync_oauth(timeout).await;
            let mut outcome = match synced {
                Err(reason) => Outcome::harness_failure(reason),
                Ok(()) => match tokio::time::timeout(timeout, run).await {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(panic)) => Outcome::harness_failure(format!(
                        "harness panicked: {}",
                        panic
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default()
                    )),
                    Err(_) => Outcome::of(Vec::new(), false, "trial timed out"),
                },
            };
            let wall = started.elapsed();
            eval.reset().await;
            let now = eval.settled_usage().await;
            let spent = now.since(usage);
            usage = now;
            // A failed trial that never reached the model stalled before the agent ran.
            if !outcome.passed && spent.calls == 0 {
                outcome.infra = true;
                outcome.reason = format!("no model call: {}", outcome.reason);
            }
            // A provider or harness failure says nothing about the agent: retry it once.
            if !outcome.infra || attempts == 2 {
                break (outcome, wall, spent);
            }
        };
        println!(
            "[shard {shard}] {} #{trial}: {} in {:.0}s, ${:.4} ({})",
            scenario.id,
            match (outcome.passed, outcome.infra) {
                (true, _) => "pass",
                (false, true) => "INFRA",
                (false, false) => "FAIL",
            },
            wall.as_secs_f64(),
            spent.usd(),
            eval.secrets()
                .iter()
                .fold(outcome.reason.clone(), |text, secret| text
                    .replace(secret.as_str(), "[redacted]"))
        );
        records.push(Record {
            index,
            id: scenario.id,
            category: scenario.category,
            level: scenario.level,
            workflow: scenario.workflow,
            trial,
            attempts,
            wall,
            usage: spent,
            outcome,
        });
    }
    let models = eval.usage_by_model().await;
    let secrets = eval.secrets();
    eval.stop().await;
    (profile, records, models, secrets)
}

struct Summary {
    id: &'static str,
    category: &'static str,
    level: Level,
    workflow: bool,
    passed: usize,
    trials: usize,
    wall: Duration,
    max_wall: Duration,
    usage: Usage,
}

fn summaries(records: &[Record]) -> Vec<Summary> {
    let mut summaries: Vec<Summary> = Vec::new();
    for record in records {
        let summary = match summaries.iter_mut().find(|s| s.id == record.id) {
            Some(summary) => summary,
            None => {
                summaries.push(Summary {
                    id: record.id,
                    category: record.category,
                    level: record.level,
                    workflow: record.workflow,
                    passed: 0,
                    trials: 0,
                    wall: Duration::ZERO,
                    max_wall: Duration::ZERO,
                    usage: Usage::default(),
                });
                summaries.last_mut().unwrap()
            }
        };
        summary.passed += usize::from(record.outcome.passed);
        summary.trials += 1;
        summary.wall += record.wall;
        summary.max_wall = summary.max_wall.max(record.wall);
        summary.usage.add(record.usage);
    }
    summaries
}

fn scorecard(
    profile: &str,
    trials: usize,
    shards: usize,
    wall: Duration,
    records: &[Record],
    by_model: &BTreeMap<String, Usage>,
) -> String {
    let summaries = summaries(records);
    let mut total = Usage::default();
    let mut failed_cost = Usage::default();
    let mut trial_time = Duration::ZERO;
    for record in records {
        total.add(record.usage);
        trial_time += record.wall;
        if !record.outcome.passed {
            failed_cost.add(record.usage);
        }
    }
    let passed = records.iter().filter(|r| r.outcome.passed).count();
    let infra = records.iter().filter(|r| r.outcome.infra).count();
    let percent = |part: usize, whole: usize| 100.0 * part as f64 / whole.max(1) as f64;

    let mut out = String::new();
    let _ = writeln!(out, "# Main-agent eval\n");
    let _ = writeln!(
        out,
        "Profile {profile}; {} scenarios × {trials} trial(s) on {shards} shard(s).\n",
        summaries.len()
    );
    let _ = writeln!(out, "| | |\n|---|---|");
    let _ = writeln!(
        out,
        "| Passed | {passed}/{} trials ({:.0}%) |",
        records.len(),
        percent(passed, records.len())
    );
    let _ = writeln!(out, "| Provider/harness failures | {infra} |");
    let _ = writeln!(out, "| Wall clock | {:.1} min |", wall.as_secs_f64() / 60.0);
    let _ = writeln!(
        out,
        "| Summed trial time | {:.1} min (mean {:.0}s) |",
        trial_time.as_secs_f64() / 60.0,
        trial_time.as_secs_f64() / records.len().max(1) as f64
    );
    let _ = writeln!(
        out,
        "| Tokens | {} in ({} cached), {} out, {} model calls |",
        total.prompt_tokens, total.cache_read_tokens, total.completion_tokens, total.calls
    );
    let _ = writeln!(
        out,
        "| Cost | ${:.4} (${:.4} per trial; ${:.4} on failed trials) |",
        total.usd(),
        total.usd() / records.len().max(1) as f64,
        failed_cost.usd()
    );
    let _ = writeln!(
        out,
        "| Unpriced model calls | {} (left out of the cost) |\n",
        total.unpriced_calls
    );

    group_table(&mut out, "By level", "Level", &summaries, |s| {
        s.level.name().to_string()
    });
    group_table(
        &mut out,
        "Workflow scenarios",
        "Workflow",
        &summaries,
        |s| if s.workflow { "[WF]" } else { "other" }.to_string(),
    );
    group_table(&mut out, "By category", "Category", &summaries, |s| {
        s.category.to_string()
    });
    quality_table(&mut out, records);

    let _ = writeln!(out, "\n## By scenario\n");
    let _ = writeln!(
        out,
        "| Scenario | Level | Category | Passed | Mean time | Tokens | Cost | Last failure |\n|---|---|---|---|---|---|---|---|"
    );
    for summary in &summaries {
        let failure = records
            .iter()
            .rev()
            .find(|r| r.id == summary.id && !r.outcome.passed)
            .map(|r| {
                r.outcome
                    .reason
                    .replace('|', "/")
                    .chars()
                    .take(160)
                    .collect::<String>()
            })
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "| {}{} | {} | {} | {}/{} | {:.0}s | {} | ${:.4} | {failure} |",
            summary.id,
            if summary.workflow { " [WF]" } else { "" },
            summary.level.name(),
            summary.category,
            summary.passed,
            summary.trials,
            summary.wall.as_secs_f64() / summary.trials.max(1) as f64,
            summary.usage.tokens(),
            summary.usage.usd()
        );
    }

    let _ = writeln!(out, "\n## By model\n");
    let _ = writeln!(
        out,
        "| Model | Calls | Tokens in | Cached | Tokens out | Cost | Unpriced calls |\n|---|---|---|---|---|---|---|"
    );
    for (model, usage) in by_model {
        let _ = writeln!(
            out,
            "| {model} | {} | {} | {} | {} | ${:.4} | {} |",
            usage.calls,
            usage.prompt_tokens,
            usage.cache_read_tokens,
            usage.completion_tokens,
            usage.usd(),
            usage.unpriced_calls
        );
    }
    out
}

/// Pass rate, time, tokens and cost per group of scenarios, in first-seen order.
fn group_table(
    out: &mut String,
    title: &str,
    label: &str,
    summaries: &[Summary],
    key: impl Fn(&Summary) -> String,
) {
    let _ = writeln!(out, "## {title}\n");
    let _ = writeln!(
        out,
        "| {label} | Scenarios | Pass rate | Mean time | Max time | Tokens | Cost |\n|---|---|---|---|---|---|---|"
    );
    let mut groups: Vec<String> = Vec::new();
    for summary in summaries {
        let group = key(summary);
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    for group in groups {
        let rows: Vec<&Summary> = summaries.iter().filter(|s| key(s) == group).collect();
        let (passed, trials) = rows
            .iter()
            .fold((0, 0), |(p, t), s| (p + s.passed, t + s.trials));
        let mut usage = Usage::default();
        rows.iter().for_each(|s| usage.add(s.usage));
        let time: Duration = rows.iter().map(|s| s.wall).sum();
        let max = rows.iter().map(|s| s.max_wall).max().unwrap_or_default();
        let _ = writeln!(
            out,
            "| {group} | {} | {passed}/{trials} ({:.0}%) | {:.0}s | {:.0}s | {} | ${:.4} |",
            rows.len(),
            100.0 * passed as f64 / trials.max(1) as f64,
            time.as_secs_f64() / trials.max(1) as f64,
            max.as_secs_f64(),
            usage.tokens(),
            usage.usd()
        );
    }
    let _ = writeln!(out);
}

/// The judge's median score per criterion, fabricated claims and checklist
/// coverage for every docs trial.
fn quality_table(out: &mut String, records: &[Record]) {
    let judged: Vec<&Record> = records
        .iter()
        .filter(|r| r.outcome.quality.is_some())
        .collect();
    if judged.is_empty() {
        return;
    }
    let _ = writeln!(out, "## Content quality\n");
    let header = judge::CRITERIA.join(" | ");
    let _ = writeln!(
        out,
        "| Scenario | Trial | {header} | Fabrications | Checklist | Note |\n|---|---|{}---|---|---|",
        "---|".repeat(judge::CRITERIA.len())
    );
    for record in judged {
        let quality = record.outcome.quality.as_ref().unwrap();
        let scores = judge::CRITERIA
            .iter()
            .map(|c| {
                quality["scores"][c]
                    .as_f64()
                    .map_or("-".to_string(), |s| format!("{s:.0}"))
            })
            .collect::<Vec<_>>()
            .join(" | ");
        let note = quality["note"]
            .as_str()
            .unwrap_or_default()
            .replace('|', "/")
            .chars()
            .take(120)
            .collect::<String>();
        let _ = writeln!(
            out,
            "| {} | {} | {scores} | {} | {:.0}% | {note} |",
            record.id,
            record.trial,
            quality["fabrications"].as_u64().unwrap_or_default(),
            100.0 * quality["checklist"].as_f64().unwrap_or_default()
        );
    }
    let _ = writeln!(out);
}
