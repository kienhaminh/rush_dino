//! Project instructions and Approved Specs are scoped context, refreshed at Epoch boundaries.
//! The provider observes frozen instructions/revisions before compaction, updated sources
//! afterward, and no automatic injection of ordinary or nested Markdown.
//! Evidence: `$CARGO_TARGET_TMPDIR/project_context/`.
use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const R1: &str = "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 30 minutes of inactivity.\n";
const R2: &str = "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword and passkey login.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 30 minutes of inactivity.\n- AC-2: passkeys are offered first.\n";

struct Evidence(Vec<Value>);

impl Evidence {
    fn write(&self, directory: &str, test: &str) {
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(directory);
        std::fs::create_dir_all(&dir).expect("evidence dir");
        let manifest = json!({
            "test": test,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "model": "recorded OpenAI-compatible stream (no live inference)",
            "runtimeHome": "disposable tempdirs, removed after the test",
            "events": self.0.len(),
        });
        let events: String = self.0.iter().map(|e| format!("{e}\n")).collect();
        let files = [
            (
                "manifest.json",
                serde_json::to_string_pretty(&manifest).unwrap() + "\n",
            ),
            ("events.jsonl", events),
            (
                "REPLAY.txt",
                format!(
                    "cargo test -p rushdino-server --test it project_context::{test} -- --nocapture\n"
                ),
            ),
        ];
        let mut sums = String::new();
        for (name, content) in &files {
            std::fs::write(dir.join(name), content).expect("write evidence");
            sums.push_str(&format!(
                "{:x}  {name}\n",
                Sha256::digest(content.as_bytes())
            ));
        }
        std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
    }

    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

/// The Project context is per-turn user context alongside the PM prompt.
pub(super) async fn system_prompt(h: &ToolHarness, conversation: &str) -> String {
    let (_, request) = h
        .tool_request(conversation, "spec", json!({"action": "list"}))
        .await;
    let messages = request["messages"].as_array().expect("provider messages");
    let system = messages
        .iter()
        .find(|message| message["role"] == "system")
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default();
    let context = messages
        .iter()
        .filter(|message| {
            message["role"] == "user"
                && message["content"].as_str().is_some_and(|content| {
                    content.contains("## Project\n") || content.contains("# Project context")
                })
        })
        .filter_map(|message| message["content"].as_str())
        .map(|content| {
            content
                .split("\n\n## Task history\n")
                .next()
                .unwrap_or(content)
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let prompt = format!("{system}\n\n{context}");
    assert!(!prompt.trim().is_empty(), "missing context: {request}");
    prompt
}

fn provider_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

async fn epochs(h: &ToolHarness, conversation: &str) -> usize {
    h.api
        .get(&format!("/api/epochs?conversationId={conversation}"))
        .await["items"]
        .as_array()
        .map_or(0, Vec::len)
}

async fn approve(
    h: &ToolHarness,
    project: &str,
    _conversation: &str,
    slug: &str,
    content: &str,
) -> (StatusCode, Value) {
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/{slug}/draft"),
            Some(json!({"title": slug, "content": content})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, submitted) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/{slug}/submit"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let revision = submitted["revision"]["id"]
        .as_str()
        .expect("submitted")
        .to_owned();
    h.api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/{slug}/revisions/{revision}/decision"),
            Some(json!({"decision": "approve"})),
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approved_specs_refresh_at_project_epoch_boundaries() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    let (_, conv_b) = h.create_project("Beta").await;
    let managed = home.path().join("projects").join(&a).join("library");
    let project_root = home.path().join("projects").join(&a);
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::create_dir_all(project_root.join("docs")).unwrap();
    std::fs::write(
        project_root.join("AGENTS.md"),
        "Project instructions: preserve provider-observed behavior.\n",
    )
    .unwrap();
    std::fs::write(
        project_root.join("README.md"),
        "Ordinary project Markdown is loaded on demand.",
    )
    .unwrap();
    std::fs::write(
        project_root.join("docs").join("AGENTS.md"),
        "Nested instructions apply only inside docs.",
    )
    .unwrap();
    std::fs::write(
        managed.join("glossary.md"),
        "**Session**: one signed-in period of an operator.",
    )
    .unwrap();
    h.api
        .post(
            &format!("/api/projects/{a}/folders"),
            json!({"path": project_root}),
        )
        .await;

    let prompt = system_prompt(&h, &conv_a).await;
    assert!(prompt.contains("# Project context"), "{prompt}");
    assert!(
        prompt.contains("You are working in this Project in your assigned role."),
        "{prompt}"
    );
    assert!(!prompt.contains("You are the PM of this Project."));
    assert!(!prompt.contains("Write Documents here."));
    assert!(
        prompt.contains("Project instructions: preserve provider-observed behavior."),
        "{prompt}"
    );
    assert!(!prompt.contains("Ordinary project Markdown is loaded on demand."));
    assert!(!prompt.contains("Nested instructions apply only inside docs."));
    assert!(!prompt.contains("**Session**: one signed-in period"));
    let (_, main_request) = h
        .tool_request("desktop", "spec", json!({"action": "list"}))
        .await;
    let prompt_main = provider_text(&main_request);
    assert!(
        !prompt_main.contains("Project instructions: preserve provider-observed behavior."),
        "{prompt_main}"
    );
    let prompt_b = system_prompt(&h, &conv_b).await;
    assert!(
        !prompt_b.contains("Project instructions: preserve provider-observed behavior."),
        "{prompt_b}"
    );
    assert!(
        !prompt_b.contains("**Session**: one signed-in period"),
        "{prompt_b}"
    );

    // Source files change only when the next Project Epoch starts. Lowercase
    // `agents.md` is the fallback once the root `AGENTS.md` is removed.
    let instructions_path = project_root.join("AGENTS.md");
    std::fs::write(
        &instructions_path,
        "Updated Project instructions: use the new workflow.\n",
    )
    .unwrap();
    let frozen = system_prompt(&h, &conv_a).await;
    assert!(frozen.contains("Project instructions: preserve provider-observed behavior."));
    assert!(!frozen.contains("Updated Project instructions: use the new workflow."));
    std::fs::remove_file(&instructions_path).unwrap();
    std::fs::write(
        project_root.join("agents.md"),
        "Fallback Project instructions: keep changes reviewable.\n",
    )
    .unwrap();
    let frozen = system_prompt(&h, &conv_a).await;
    assert!(frozen.contains("Project instructions: preserve provider-observed behavior."));
    assert!(!frozen.contains("Fallback Project instructions: keep changes reviewable."));
    h.api
        .call(Method::POST, &format!("/api/sessions/{conv_a}/reset"), None)
        .await;
    let prompt = system_prompt(&h, &conv_a).await;
    assert!(
        prompt.contains("Fallback Project instructions: keep changes reviewable."),
        "{prompt}"
    );
    assert!(!prompt.contains("Project instructions: preserve provider-observed behavior."));
    assert!(!prompt.contains("Updated Project instructions: use the new workflow."));
    assert!(!prompt.contains("Ordinary project Markdown is loaded on demand."));
    assert!(!prompt.contains("Nested instructions apply only inside docs."));
    assert!(!system_prompt(&h, &conv_b)
        .await
        .contains("Fallback Project instructions: keep changes reviewable."));
    let (_, main_request) = h
        .tool_request("desktop", "spec", json!({"action": "list"}))
        .await;
    assert!(!provider_text(&main_request)
        .contains("Fallback Project instructions: keep changes reviewable."));

    // Approved Specs become context at the next Epoch boundary.
    let before = epochs(&h, &conv_a).await;
    let (status, _) = approve(&h, &a, &conv_a, "login", R1).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!system_prompt(&h, &conv_a).await.contains("login r1"));
    h.api
        .call(Method::POST, &format!("/api/sessions/{conv_a}/reset"), None)
        .await;
    let prompt = system_prompt(&h, &conv_a).await;
    evidence.record("context.r1", json!(prompt));
    assert!(
        prompt.contains(
            "### login (login r1)\n- AC-1: sessions expire after 30 minutes of inactivity."
        ),
        "{prompt}"
    );
    assert!(
        epochs(&h, &conv_a).await > before,
        "reset started no new Epoch"
    );
    let (status, _) = approve(&h, &a, &conv_a, "login", R2).await;
    assert_eq!(status, StatusCode::OK);
    let frozen = system_prompt(&h, &conv_a).await;
    assert!(frozen.contains("### login (login r1)"), "{frozen}");
    assert!(!frozen.contains("### login (login r2)"), "{frozen}");
    let history_path = managed.join("history.txt");
    std::fs::write(&history_path, "Previous task observation.\n".repeat(300)).unwrap();
    std::fs::write(
        project_root.join("agents.md"),
        "Compaction refreshed Project instructions.\n",
    )
    .unwrap();
    let frozen = system_prompt(&h, &conv_a).await;
    assert!(frozen.contains("Fallback Project instructions: keep changes reviewable."));
    assert!(!frozen.contains("Compaction refreshed Project instructions."));
    let history = h.tool(&conv_a, "read", json!({"path": history_path})).await;
    assert!(history.contains("Previous task observation."), "{history}");
    let before_compaction = epochs(&h, &conv_a).await;
    h.stop().await;
    let h = ToolHarness::start(home.path(), |config| {
        config.compaction.threshold = 0.01;
        config.compaction.keep_recent = 0.005;
    })
    .await;
    let compacting = system_prompt(&h, &conv_a).await;
    assert!(compacting.contains("### login (login r1)"), "{compacting}");
    assert!(!compacting.contains("### login (login r2)"), "{compacting}");
    assert!(
        epochs(&h, &conv_a).await > before_compaction,
        "compaction did not refresh the Epoch"
    );
    let prompt = system_prompt(&h, &conv_a).await;
    assert!(
        prompt.contains("Compaction refreshed Project instructions."),
        "{prompt}"
    );
    assert!(!prompt.contains("Fallback Project instructions: keep changes reviewable."));
    evidence.record("context.r2", json!(prompt));
    assert!(prompt.contains("### login (login r2)"));
    assert!(prompt.contains("- AC-2: passkeys are offered first."));
    assert!(
        prompt.contains("#### scope (changed)\nPassword and passkey login."),
        "{prompt}"
    );
    assert!(!prompt.contains("#### goal"));
    assert!(!system_prompt(&h, &conv_b).await.contains("login r2"));

    std::fs::write(managed.join("notes.md"), "Deploys happen on Tuesdays.").unwrap();
    h.api
        .call(Method::POST, &format!("/api/sessions/{conv_a}/reset"), None)
        .await;
    assert!(!system_prompt(&h, &conv_a)
        .await
        .contains("Deploys happen on Tuesdays."));
    for method in [Method::GET, Method::POST, Method::DELETE] {
        let (status, _) = h
            .api
            .call(
                method,
                &format!("/api/projects/{a}/pins"),
                Some(json!({"path": "notes.md"})),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    evidence.write(
        "project_context",
        "approved_specs_refresh_at_project_epoch_boundaries",
    );
    h.stop().await;
}
