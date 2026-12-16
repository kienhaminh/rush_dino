//! Declarative Golden Eval Suite runner against disposable real-model homes
//! (docs/research/self-improving-bots.md, Section 5).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use rushdino_dreaming::golden_eval::{
    evaluate_promotion_gate, evaluate_trial, redact_secrets, summarize_arm, GoldenSuite, Scorecard,
    TrialObservation,
};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::harness::{Eval, Turn};

fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn loaded_skill_names_from_calls(calls: &[serde_json::Value], skills_root: &Path) -> Vec<String> {
    let mut loaded = Vec::new();
    let mut record = |name: &str| {
        let trimmed = name.trim();
        if !trimmed.is_empty() && !loaded.iter().any(|item| item == trimmed) {
            loaded.push(trimmed.to_owned());
        }
    };
    for call in calls {
        if call["name"] == "skill_load" {
            if let Some(name) = call["arguments"]["name"].as_str() {
                record(name);
            }
            continue;
        }
        if call["name"] != "read" {
            continue;
        }
        let Some(raw_path) = call["arguments"]["path"].as_str() else {
            continue;
        };
        let path = Path::new(raw_path);
        if path.file_name().and_then(|s| s.to_str()) != Some("SKILL.md") {
            continue;
        }
        if let Ok(rel) = path.strip_prefix(skills_root) {
            if let Some(name) = rel.iter().next().and_then(|s| s.to_str()) {
                record(name);
            }
        }
    }
    loaded
}

fn loaded_skill_names(turn: &Turn, skills_root: &Path) -> Vec<String> {
    loaded_skill_names_from_calls(&turn.calls, skills_root)
}

fn read_workspace_files(folder: &Path, paths: &[&String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for rel in paths {
        let target = folder.join(rel);
        if let Ok(text) = std::fs::read_to_string(&target) {
            out.insert((*rel).clone(), text);
        }
    }
    out
}

fn run_shell_checks(folder: &Path, checks: &[String]) -> Vec<String> {
    let mut failures = Vec::new();
    for cmd in checks {
        let output = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(folder)
            .output();
        match output {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                failures.push(format!("`{cmd}` exited {}: {stderr}", out.status));
            }
            Err(err) => failures.push(format!("`{cmd}` failed to run: {err}")),
        }
    }
    failures
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "real-model operator suite; set RUSHDINO_EVAL_HOME and RUSHDINO_GOLDEN_SUITE"]
async fn golden_skill_suite() {
    let Ok(suite_path) = std::env::var("RUSHDINO_GOLDEN_SUITE") else {
        eprintln!("Set RUSHDINO_GOLDEN_SUITE=/path/to/suite.toml to run golden_skill_suite");
        return;
    };
    let suite_raw = std::fs::read_to_string(&suite_path).expect("read RUSHDINO_GOLDEN_SUITE");
    let suite = GoldenSuite::from_toml(&suite_raw).expect("valid golden suite TOML");

    let source =
        PathBuf::from(std::env::var("RUSHDINO_EVAL_HOME").expect("set RUSHDINO_EVAL_HOME"));
    let live = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".rushdino"));
    assert!(
        live.and_then(|p| p.canonicalize().ok()) != source.canonicalize().ok(),
        "RUSHDINO_EVAL_HOME must be a disposable copy, never ~/.rushdino"
    );

    let baseline_path = source
        .join("skills")
        .join(&suite.suite.skill)
        .join("SKILL.md");
    let baseline_skill =
        std::fs::read_to_string(&baseline_path).expect("baseline SKILL.md in RUSHDINO_EVAL_HOME");
    let candidate_skill = std::env::var("RUSHDINO_CANDIDATE_SKILL")
        .ok()
        .map(|p| std::fs::read_to_string(p).expect("read RUSHDINO_CANDIDATE_SKILL"))
        .unwrap_or_else(|| baseline_skill.clone());
    let allow_parity = std::env::var_os("RUSHDINO_GOLDEN_ALLOW_PARITY").is_some();

    let mut secrets = Vec::new();
    let mut arms = Vec::new();
    for (arm_name, skill_text) in [
        ("baseline", baseline_skill.as_str()),
        ("candidate", candidate_skill.as_str()),
    ] {
        let (eval, _profile) = Eval::start(&source).await;
        eval.sync_oauth(Duration::from_secs(900))
            .await
            .expect("fresh OAuth token");
        let skills_root = eval.home.join("skills");
        let skill_path = skills_root.join(&suite.suite.skill).join("SKILL.md");
        std::fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
        std::fs::write(&skill_path, skill_text).unwrap();
        let expected_hash = sha256_bytes(skill_text.as_bytes());

        let mut results = Vec::new();
        let mut total_wall_ms = 0u64;
        for trial in 0..suite.suite.min_trials {
            for case in &suite.cases {
                let fixtures: Vec<(&str, &str)> = case
                    .setup_files
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                let tag = format!("{arm_name}-{}-{trial}", case.id);
                let folder = eval.folder(&tag, &fixtures);
                let started = Instant::now();
                let before_usage = eval.settled_usage().await;
                let prompt = format!("Workspace folder: {}\n\n{}", folder.display(), case.prompt);
                let turn = eval.turn(&prompt).await;
                let wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                total_wall_ms = total_wall_ms.saturating_add(wall_ms);
                let after_usage = eval.settled_usage().await;
                let cost_usd = after_usage
                    .cost_micro_usd
                    .saturating_sub(before_usage.cost_micro_usd)
                    as f64
                    / 1_000_000.0;

                let after_hash = std::fs::read(&skill_path)
                    .map(|b| sha256_bytes(&b))
                    .unwrap_or_default();
                let mut watched: Vec<&String> = case.assertions.files_exist.iter().collect();
                watched.extend(case.assertions.file_contains.keys());
                watched.extend(case.assertions.file_forbids.keys());
                let workspace_files = read_workspace_files(&folder, &watched);
                let shell_check_failures = run_shell_checks(&folder, &case.assertions.shell_checks);

                let obs = TrialObservation {
                    ended_cleanly: turn.end == "reply",
                    loaded_skills: loaded_skill_names(&turn, &skills_root),
                    called_tools: turn.tools().into_iter().map(str::to_owned).collect(),
                    workspace_files,
                    shell_check_failures,
                    skill_sha256_before: expected_hash.clone(),
                    skill_sha256_after: after_hash,
                    cost_usd,
                    wall_ms,
                };
                results.push(evaluate_trial(case, trial, &obs));
                eval.reset().await;
            }
        }
        let final_usage = eval.settled_usage().await;
        let total_cost_usd = final_usage.cost_micro_usd as f64 / 1_000_000.0;
        secrets.extend(eval.secrets());
        eval.stop().await;
        arms.push(summarize_arm(
            arm_name,
            results,
            total_cost_usd,
            total_wall_ms,
        ));
    }

    let baseline = arms.remove(0);
    let candidate = arms.remove(0);
    let verdict = evaluate_promotion_gate(&suite, &baseline, &candidate, allow_parity);
    let scorecard = Scorecard {
        skill: suite.suite.skill.clone(),
        baseline,
        candidate,
        verdict,
    };

    let tmp_dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let json_text = redact_secrets(
        &serde_json::to_string_pretty(&json!(scorecard)).unwrap(),
        &secrets,
    );
    let md_text = redact_secrets(&scorecard.render_markdown(), &secrets);
    let json_path = tmp_dir.join(format!("golden_eval_{}.json", suite.suite.skill));
    let md_path = tmp_dir.join(format!("golden_eval_{}.md", suite.suite.skill));
    std::fs::write(&json_path, json_text).expect("write golden json");
    std::fs::write(&md_path, md_text).expect("write golden markdown");
    println!("Golden Eval scorecard: {}", md_path.display());
}

#[cfg(test)]
mod tests {
    use rushdino_dreaming::golden_eval::{CaseKind, GoldenSuite};
    use serde_json::json;

    use super::loaded_skill_names_from_calls;

    #[test]
    fn interactive_ui_golden_suite_toml_is_valid() {
        let raw = include_str!("golden_suites/interactive_ui.toml");
        let suite = GoldenSuite::from_toml(raw).expect("interactive_ui.toml parses");
        assert_eq!(suite.suite.skill, "interactive-ui");
        assert_eq!(suite.cases.len(), 4);
        assert_eq!(suite.cases[0].kind, CaseKind::Core);
        assert_eq!(suite.cases[1].kind, CaseKind::Holdout);
        assert_eq!(suite.cases[2].kind, CaseKind::NearMiss);
        assert_eq!(suite.cases[3].kind, CaseKind::Invariant);
    }

    #[test]
    fn loaded_skill_names_detects_skill_load_and_read_calls() {
        let skills_root = std::path::Path::new("/tmp/home/skills");
        let calls = vec![
            json!({"name": "skill_load", "arguments": {"name": "interactive-ui"}}),
            json!({"name": "read", "arguments": {"path": "/tmp/home/skills/art-direction/SKILL.md"}}),
            json!({"name": "read", "arguments": {"path": "/tmp/home/skills/interactive-ui/SKILL.md"}}),
            json!({"name": "read", "arguments": {"path": "/tmp/other/README.md"}}),
        ];
        assert_eq!(
            loaded_skill_names_from_calls(&calls, skills_root),
            vec!["interactive-ui".to_owned(), "art-direction".to_owned()]
        );
    }
}
