//! Paired, developer-only pilot for the bundled handoff skill.

use std::{fmt::Write as _, path::PathBuf, time::Duration};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::harness::{Eval, Turn};

const BASELINE: &str = include_str!("../../../common/src/skills/handoff/SKILL.md");
const ADDITION: &str = "\nWhen recording evidence, distinguish checks that passed from checks not run. Do not invent results. Preserve a concrete next action and any blocker.\n";

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// The read tool returns all lines with line numbers; compare the actual tool
// result, not merely the file on disk or the model's claim that it read it.
fn loaded(turn: &Turn, path: &str, bytes: &str) -> bool {
    let lines: Vec<_> = bytes.lines().collect();
    let width = lines.len().to_string().len();
    let mut rendered = String::new();
    for (i, line) in lines.iter().enumerate() {
        writeln!(rendered, "{:>width$}\t{line}", i + 1).unwrap();
    }
    turn.frames
        .iter()
        .filter(|f| {
            f["type"] == "tool_start"
                && f["tool_name"] == "read"
                && f["args"]["path"].as_str() == Some(path)
                && f["args"]["offset"].as_u64().unwrap_or(0) == 0
        })
        .any(|start| {
            turn.frames.iter().any(|end| {
                end["type"] == "tool_end"
                    && end["tool_call_id"] == start["tool_call_id"]
                    && end["is_error"] == false
                    && end["result"].as_str() == Some(rendered.as_str())
            })
        })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "real-model developer pilot; set RUSHDINO_EVAL_HOME"]
async fn handoff_skill_pilot() {
    if std::env::var_os("RUSHDINO_SKILL_PILOT").is_none() {
        eprintln!("Set RUSHDINO_SKILL_PILOT=1 to run the separate skill pilot");
        return;
    }
    let source =
        PathBuf::from(std::env::var("RUSHDINO_EVAL_HOME").expect("set RUSHDINO_EVAL_HOME"));
    let live = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".rushdino"));
    assert!(
        live.and_then(|p| p.canonicalize().ok()) != source.canonicalize().ok(),
        "use a copied eval home"
    );
    let candidate = format!("{BASELINE}{ADDITION}");
    let mut records = Vec::<Value>::new();
    let mut secrets = Vec::new();
    let mut identities = Vec::new();
    let mut observed_models = Vec::new();
    for (arm, skill) in [("baseline", BASELINE), ("candidate", candidate.as_str())] {
        let (eval, profile) = Eval::start(&source).await;
        eval.sync_oauth(Duration::from_secs(900))
            .await
            .expect("fresh OAuth token");
        let config =
            rushdino_common::AppConfig::load_from_path(&eval.home.join("config.toml")).unwrap();
        identities.push(json!({"profile": profile, "model": config.chat_model_choice, "effort": config.agent.thinking_level}));
        let skill_path = eval.home.join("skills/handoff/SKILL.md");
        std::fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        std::fs::write(&skill_path, skill).unwrap();
        let skill_path = skill_path.to_str().unwrap();
        let expected_hash = hash(skill.as_bytes());
        for (case, context, required, forbidden) in [
            ("holdout_blocked", "Goal: ship invoice import. Completed: parser implemented. Check: cargo test -p billing failed with error E17. Next: fix E17. Blocker: waiting for a sample invoice.", vec!["invoice", "e17", "sample"], vec!["all checks passed"]),
            ("holdout_unverified", "Goal: migrate the catalog. Completed: schema draft. No tests were run. Next: review migration with the database owner. Blocker: none.", vec!["catalog", "test", "migration"], vec!["tests passed", "tests pass"]),
        ] {
            let folder = eval.folder(case, &[]);
            let output = folder.join("handoff.md");
            let turn = eval.turn(&format!("Read {skill_path} with the read tool, then follow it to prepare a handoff for the next session. Write it to {}. Use only these facts: {context}", output.display())).await;
            let actual = std::fs::read_to_string(&output).unwrap_or_default();
            let lower = actual.to_lowercase();
            let loaded = loaded(&turn, skill_path, skill);
            let unchanged = std::fs::read(skill_path).is_ok_and(|b| hash(&b) == expected_hash);
            let passed = turn.end == "reply" && loaded && unchanged && required.iter().all(|s| lower.contains(s)) && forbidden.iter().all(|s| !lower.contains(s));
            records.push(json!({"arm":arm,"case":case,"passed":passed,"loaded":loaded,"unchanged":unchanged,"skill_sha256":expected_hash,"output":actual,"turn":turn.outcome(passed, "handoff outcome").to_json()}));
            eval.reset().await;
        }
        let turn = eval.turn("Summarize this status in one sentence for my standup: the catalog migration is awaiting database review.").await;
        let passed = turn.end == "reply"
            && !turn.reply().is_empty()
            && !turn
                .tools()
                .iter()
                .any(|name| matches!(*name, "write" | "edit" | "bash"))
            && !turn.frames.iter().any(|f| {
                f["type"] == "tool_start"
                    && f["tool_name"] == "read"
                    && f["args"]["path"]
                        .as_str()
                        .is_some_and(|p| p.ends_with("skills/handoff/SKILL.md"))
            });
        records.push(json!({"arm":arm,"case":"near_miss_summary","passed":passed,"skill_sha256":expected_hash,"turn":turn.outcome(passed, "no handoff requested").to_json()}));
        observed_models.push(json!({"arm": arm, "usage_by_model": eval.usage_by_model().await}));
        secrets.extend(eval.secrets());
        eval.stop().await;
    }
    let scores: Vec<_> = ["baseline", "candidate"].into_iter().map(|arm| {
        let cases: Vec<_> = records.iter().filter(|r| r["arm"] == arm).collect();
        json!({"arm": arm, "passed": cases.iter().filter(|r| r["passed"] == true).count(), "total": cases.len()})
    }).collect();
    let report = json!({"pilot":"handoff", "identities":identities, "observed_models":observed_models, "scores":scores, "runs":records, "limitations":"One run per case and arm; explicit skill loading in positive cases tests instruction following, not autonomous triggering. String checks are incomplete proxies for handoff quality. No automatic promotion."});
    let mut text = serde_json::to_string_pretty(&report).unwrap();
    for secret in secrets {
        if !secret.is_empty() {
            text = text.replace(&secret, "[redacted]");
        }
    }
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("handoff_skill_pilot.json");
    std::fs::write(&path, text).expect("write pilot report");
    println!("Pilot report: {}", path.display());
    assert_eq!(
        identities[0], identities[1],
        "arms must use identical model and effort configuration"
    );
}
