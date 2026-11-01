//! `rushdino init` brings the agent-cli skill in an existing home up to date
//! without touching a copy the operator edited. Writes
//! `$CARGO_TARGET_TMPDIR/agent_cli_skill.json`.
//!
//! Failure modes this guards:
//! - a copy installed by an earlier release stays stale because it predates the manifest;
//! - a refreshed copy is not tracked, so the next release cannot update it;
//! - an operator's own agent-cli skill is overwritten on init;
//! - an edit made after the refresh is overwritten by the next init;
//! - a fresh home gets no agent-cli skill.
use std::{path::Path, process::Command};

use serde_json::{json, Value};

const CURRENT: &str = include_str!("../../../common/src/skills/agent-cli/SKILL.md");
const SHIPPED_BEFORE_MANIFEST: &str = include_str!("../fixtures/agent-cli-skill-6889be9b.md");

fn skill_path(home: &Path) -> std::path::PathBuf {
    home.join("skills/agent-cli/SKILL.md")
}

fn seed(home: &Path, content: &str) {
    let path = skill_path(home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn init(home: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .env("RUSHDINO_ASSETS_BASE", "http://127.0.0.1:9")
        .args(["init", "--no-web"])
        .output()
        .expect("run rushdino init");
    assert!(output.status.success(), "{output:?}");
    let manifest: Value = std::fs::read_to_string(home.join("skills/.bundled_manifest.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    json!({
        "skill": std::fs::read_to_string(skill_path(home)).ok(),
        "tracked": manifest["files"]["agent-cli/SKILL.md"].as_str().is_some(),
    })
}

#[test]
fn init_refreshes_a_stale_agent_cli_skill_and_keeps_edits() {
    let mut transcript = Vec::new();

    let stale = tempfile::tempdir().unwrap();
    seed(stale.path(), SHIPPED_BEFORE_MANIFEST);
    let refreshed = init(stale.path());
    assert_eq!(refreshed["skill"], CURRENT, "stale copy was not refreshed");
    assert_eq!(refreshed["tracked"], true, "refreshed copy is not tracked");
    assert!(CURRENT.contains("rushdino project "));
    assert!(!CURRENT.contains("shell_exec"));
    transcript.push(json!({ "case": "stale shipped copy", "after": refreshed }));

    let edited = "---\nname: agent-cli\ndescription: my notes\n---\nmine\n";
    std::fs::write(skill_path(stale.path()), edited).unwrap();
    let after_edit = init(stale.path());
    assert_eq!(
        after_edit["skill"], edited,
        "edit after refresh was overwritten"
    );
    transcript.push(json!({ "case": "edited after refresh", "after": after_edit }));

    let own = tempfile::tempdir().unwrap();
    let authored = "---\nname: agent-cli\ndescription: written by hand\n---\nown\n";
    seed(own.path(), authored);
    let kept = init(own.path());
    assert_eq!(
        kept["skill"], authored,
        "operator's own copy was overwritten"
    );
    assert_eq!(kept["tracked"], false);
    transcript.push(json!({ "case": "operator-authored copy", "after": kept }));

    let fresh = tempfile::tempdir().unwrap();
    let installed = init(fresh.path());
    assert_eq!(
        installed["skill"], CURRENT,
        "fresh home has no agent-cli skill"
    );
    transcript.push(json!({ "case": "fresh home", "after": installed }));

    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent_cli_skill.json"),
        serde_json::to_string_pretty(&transcript).unwrap(),
    )
    .unwrap();
}
