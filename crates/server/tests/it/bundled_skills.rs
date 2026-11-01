//! The bundled skills are installed from the binary in the Agent Skills
//! format, each with its Suite, and the PM of a Project is pointed at them.
//! Production `build_app_with_state` restarted on one home, real migrations,
//! HMAC, a recorded LLM at the HTTP seam. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/bundled_skills/`.
//!
//! Failure modes this guards:
//! - a bundled skill is missing on disk, from `/api/skills`, or from the
//!   prompt's skill index, or breaks the Agent Skills format;
//! - a skill in the pre-standard format is dropped instead of migrated, loses
//!   its tools or metadata, or a migrated pristine bundled file stops being
//!   updatable;
//! - a skill whose name does not match its folder is loaded;
//! - a restart overwrites an operator's edit, or does not restore a deleted file;
//! - a skill ships no Suite, a restart duplicates Suites or versions, or
//!   changed inputs get no new version;
//! - a Suite fixture names a tool a Trial runs live, so it is never used, or a tool no agent
//!   holds (stand in for a `rushdino` command with a CLI fixture instead);
//! - a Project's PM is not pointed at the spec skills, or Main is;
//! - a built-in skill can be overwritten through the API.
use std::collections::BTreeSet;

use crate::support::{server::open_db, tool_llm::ToolHarness};

use reqwest::{Method, StatusCode};
use rushdino_common::{skill_format, skills};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SPEC_SKILLS: [&str; 6] = [
    "library-research",
    "spec-grilling",
    "spec-authoring",
    "spec-bootstrap",
    "project-glossary",
    "spec-verification",
];
const GENERAL_SKILLS: [&str; 14] = [
    "setup-project-docs",
    "implement",
    "testing",
    "diagnosing-bugs",
    "code-review",
    "codebase-design",
    "prototype",
    "resolving-merge-conflicts",
    "triage",
    "handoff",
    "retro",
    "writing",
    "image-generator",
    "avatar",
];
/// Tools a Trial runs for real; a fixture for one of them is never returned.
const TRIAL_LIVE_TOOLS: [&str; 17] = [
    "write",
    "edit",
    "glob",
    "grep",
    "message",
    "conversation_history",
    "knowledge_graph",
    "read",
    "web_search",
    "web_fetch",
    "bash",
    "memory_write",
    "memory_search",
    "cron_list",
    "cron_manage",
    "skill_search",
    "skill_load",
];
/// Basic tools a Trial blocks, the only ones a tool fixture can stand in for.
const TRIAL_FIXTURE_TOOLS: [&str; 2] = ["request_user_input", "delegate"];
const LEGACY: &str = "---\nname: release-notes\ndescription: Write release notes from merged changes.\n\
tools: read, grep\ncategory: writing\ntags: release, notes\n---\n\n# Release notes\n\nList the changes.\n";

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn turn_context(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|message| {
            message["role"] == "system"
                || message["role"] == "developer"
                || (message["role"] == "user"
                    && message["content"].as_str().is_some_and(|content| {
                        content.contains("## Project\n") || content.contains("# Project context")
                    }))
        })
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

async fn system_prompt(h: &ToolHarness, project_pm: &str) -> String {
    let (_, request) = h
        .tool_request(project_pm, "library_search", json!({"query": "login"}))
        .await;
    turn_context(&request)
}

async fn skill_suites(h: &ToolHarness) -> Vec<Value> {
    h.api.get("/api/suites").await["items"]
        .as_array()
        .expect("suites")
        .iter()
        .filter(|suite| suite["skill"].is_string())
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bundled_skills_install_with_suites_and_guide_the_pm() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let skills_dir = home.path().join("skills");

    // An operator's skill and a synced bundled skill, both pre-standard, and a
    // skill whose name does not match its folder.
    for (dir, content) in [
        ("release-notes", LEGACY.to_owned()),
        (
            "rushdino-cli",
            LEGACY.replace("release-notes", "rushdino-cli"),
        ),
        (
            "broken",
            "---\nname: not-broken\ndescription: Mismatched.\n---\n\nBody.\n".to_owned(),
        ),
    ] {
        std::fs::create_dir_all(skills_dir.join(dir)).unwrap();
        std::fs::write(skills_dir.join(dir).join("SKILL.md"), content).unwrap();
    }
    let legacy_cli = LEGACY.replace("release-notes", "rushdino-cli");
    std::fs::write(
        skills_dir.join(".bundled_manifest.json"),
        json!({"version": "0.0.0", "files": {"rushdino-cli/SKILL.md": sha(&legacy_cli)}})
            .to_string(),
    )
    .unwrap();

    let h = ToolHarness::start(home.path(), |_| {}).await;

    // Every installed skill is in the standard format and named after its folder.
    let mut installed = BTreeSet::new();
    for entry in std::fs::read_dir(&skills_dir).unwrap() {
        let path = entry.unwrap().path();
        let Ok(content) = std::fs::read_to_string(path.join("SKILL.md")) else {
            continue;
        };
        let dir = path.file_name().unwrap().to_string_lossy().into_owned();
        match skill_format::parse_installed(&dir, &content) {
            Ok(_) => {
                installed.insert(dir);
            }
            Err(error) => {
                assert_eq!(dir, "broken", "{dir}: {error}");
                evidence.record("invalid.broken", json!(error.to_string()));
            }
        }
    }
    for skill in SPEC_SKILLS.iter().chain(&GENERAL_SKILLS) {
        assert!(installed.contains(*skill), "{skill} not installed");
    }
    for (path, content) in skills::EMBEDDED_SKILL_FILES {
        assert_eq!(
            std::fs::read_to_string(skills_dir.join(path)).unwrap(),
            *content,
            "{path}"
        );
    }
    assert!(skills_dir.join("NOTICE.md").exists());

    let migrated = std::fs::read_to_string(skills_dir.join("release-notes/SKILL.md")).unwrap();
    evidence.record("migrated.release-notes", json!(migrated));
    let document = skill_format::parse_installed("release-notes", &migrated).unwrap();
    assert_eq!(
        document.frontmatter.allowed_tools.as_deref(),
        Some("read grep")
    );
    assert_eq!(document.frontmatter.metadata["category"], "writing");
    assert_eq!(document.frontmatter.metadata["tags"], "release, notes");
    assert!(document.body.starts_with("# Release notes"));
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(skills_dir.join(".bundled_manifest.json")).unwrap(),
    )
    .unwrap();
    let cli = std::fs::read_to_string(skills_dir.join("rushdino-cli/SKILL.md")).unwrap();
    assert_eq!(
        manifest["files"]["rushdino-cli/SKILL.md"],
        sha(&cli),
        "a migrated pristine bundled file must stay pristine"
    );

    // The API lists them, built-ins are protected, saves use the standard format.
    let listed = h.api.get("/api/skills").await;
    let by_name = |name: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
    };
    for skill in SPEC_SKILLS.iter().chain(&GENERAL_SKILLS) {
        assert_eq!(
            by_name(skill).map(|s| s["isBuiltIn"].clone()),
            Some(json!(true)),
            "{skill}"
        );
    }
    let release = by_name("release-notes").expect("migrated skill listed");
    assert_eq!(release["tools"], json!(["read", "grep"]));
    assert_eq!(release["isBuiltIn"], false);
    assert!(by_name("not-broken").is_none() && by_name("broken").is_none());
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            "/api/skills",
            Some(json!({"name": "testing", "description": "mine", "instructions": "x"})),
        )
        .await;
    evidence.record("upsert.built_in", refused.clone());
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, saved) = h
        .api
        .call(
            Method::POST,
            "/api/skills",
            Some(json!({"name": "standup", "description": "Summarise yesterday: done, next, blocked.",
                        "instructions": "# Standup", "tools": ["conversation_history"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let written = std::fs::read_to_string(skills_dir.join("standup/SKILL.md")).unwrap();
    evidence.record("upsert.standup", json!(written));
    let standup = skill_format::parse_installed("standup", &written).unwrap();
    assert_eq!(
        standup.frontmatter.allowed_tools.as_deref(),
        Some("conversation_history")
    );

    // A skill lists the teammates that have it, and its Suite when it ships one.
    let (status, teammate) = h
        .api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({"name": "note taker", "description": "Takes notes",
                        "systemPrompt": "You take notes.", "skills": "standup, testing"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{teammate}");
    let listed = h.api.get("/api/skills").await;
    let skill = |name: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
            .unwrap()
    };
    let taker = json!([{"id": "note-taker", "name": "Note Taker"}]);
    assert_eq!(skill("standup")["usedBy"], taker);
    assert_eq!(skill("testing")["usedBy"], taker);
    assert_eq!(skill("handoff")["usedBy"], json!([]));
    assert!(
        skill("standup")["evals"].is_null(),
        "an operator's skill has no Suite"
    );
    let testing_evals = skill("testing")["evals"].clone();
    assert!(
        testing_evals["inputs"].as_u64().unwrap() >= 1,
        "{testing_evals}"
    );
    assert!(testing_evals["lastRun"].is_null(), "{testing_evals}");
    evidence.record(
        "skills.used_by_and_evals",
        json!({"standup": skill("standup"), "testing": skill("testing")}),
    );

    // Each bundled skill ships one Suite whose fixtures reach blocked tools.
    let suites = skill_suites(&h).await;
    evidence.record("suites", json!(suites));
    let names: BTreeSet<String> = suites
        .iter()
        .map(|s| s["skill"].as_str().unwrap().to_owned())
        .collect();
    let expected: BTreeSet<String> = SPEC_SKILLS
        .iter()
        .chain(&GENERAL_SKILLS)
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(names, expected);
    for suite in &suites {
        assert_eq!(suite["latestVersion"], 1, "{suite}");
        let id = suite["id"].as_str().unwrap();
        let detail = h.api.get(&format!("/api/suites/{id}")).await;
        let inputs = detail["versions"][0]["inputs"].as_array().unwrap();
        assert!(!inputs.is_empty(), "{suite}");
        for input in inputs {
            for tool in input["fixtures"].as_object().unwrap().keys() {
                assert!(
                    !TRIAL_LIVE_TOOLS.contains(&tool.as_str()),
                    "{}: fixture for live tool {tool}",
                    suite["skill"]
                );
                assert!(
                    TRIAL_FIXTURE_TOOLS.contains(&tool.as_str()),
                    "{}: fixture for {tool}, which no agent holds",
                    suite["skill"]
                );
            }
            for fixture in input["cli"].as_array().into_iter().flatten() {
                assert!(
                    fixture["command"]
                        .as_str()
                        .is_some_and(|c| c.starts_with("rushdino ")),
                    "{}: {fixture}",
                    suite["skill"]
                );
            }
        }
    }

    // The PM of a Project is pointed at the spec skills; Main is not.
    let (project, pm_agent_id) = h.create_project("Alpha").await;
    let prompt = system_prompt(&h, &pm_agent_id).await;
    evidence.record("prompt.project", json!(prompt));
    assert!(prompt.contains("# Project context"), "{prompt}");
    let managed = home.path().join("projects").join(&project).join("library");
    assert!(prompt.contains(&format!("`{}`", managed.display())));
    for skill in SPEC_SKILLS {
        assert!(
            prompt.contains(&format!("`{skill}`")),
            "workflow misses {skill}"
        );
    }
    assert!(
        !prompt.contains("\n- setup-project-docs: "),
        "installed skills are discovered live rather than frozen into the prompt"
    );
    let main = system_prompt(&h, rushdino_common::models::DESKTOP_CONVERSATION_ID).await;
    assert!(!main.contains("# Project context"));

    // A restart keeps edits, restores deletions, and versions only changed Suites.
    let edited = std::fs::read_to_string(skills_dir.join("testing/SKILL.md"))
        .unwrap()
        .replace("# Testing", "# Testing (house rules)");
    std::fs::write(skills_dir.join("testing/SKILL.md"), &edited).unwrap();
    std::fs::remove_file(skills_dir.join("triage/SKILL.md")).unwrap();
    let handoff = suites.iter().find(|s| s["skill"] == "handoff").unwrap();
    let pool = open_db(home.path()).await;
    sqlx::query("UPDATE suite_versions SET inputs_json = '[]' WHERE suite_id = ?")
        .bind(handoff["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    assert_eq!(
        std::fs::read_to_string(skills_dir.join("testing/SKILL.md")).unwrap(),
        edited
    );
    assert!(skills_dir.join("triage/SKILL.md").exists());
    let restarted = skill_suites(&h).await;
    evidence.record("suites.restarted", json!(restarted));
    assert_eq!(restarted.len(), expected.len());
    for suite in &restarted {
        let want = if suite["skill"] == "handoff" { 2 } else { 1 };
        assert_eq!(suite["latestVersion"], want, "{suite}");
    }

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bundled_skills");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "bundled_skills_install_with_suites_and_guide_the_pm",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdir, removed after the test",
        "skills": expected,
        "events": evidence.0.len(),
    });
    let events: String = evidence.0.iter().map(|e| format!("{e}\n")).collect();
    let files = [
        (
            "manifest.json",
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        (
            "REPLAY.txt",
            "cargo test -p rushdino-server --test it bundled_skills:: -- --nocapture\n".to_owned(),
        ),
    ];
    let mut sums = String::new();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).expect("write evidence");
        sums.push_str(&format!("{}  {name}\n", sha(content)));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
}
