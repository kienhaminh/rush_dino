//! Approved Specs are Project-scoped context, refreshed at Epoch boundaries.
//! The provider observes stable revisions before compaction, updated criteria
//! and changed sections afterward, and no automatic Library document injection.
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
    conversation: &str,
    slug: &str,
    content: &str,
) -> (StatusCode, Value) {
    h.tool(
        conversation,
        "spec",
        json!({"action": "draft", "slug": slug, "title": slug, "content": content}),
    )
    .await;
    let submitted: Value = serde_json::from_str(
        &h.tool(
            conversation,
            "spec",
            json!({"action": "submit", "slug": slug}),
        )
        .await,
    )
    .unwrap();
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
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(
        managed.join("glossary.md"),
        "**Session**: one signed-in period of an operator.",
    )
    .unwrap();

    let prompt = system_prompt(&h, &conv_a).await;
    assert!(prompt.contains("# Project context"), "{prompt}");
    assert!(!prompt.contains("**Session**: one signed-in period"));
    let prompt_b = system_prompt(&h, &conv_b).await;
    assert!(
        !prompt_b.contains("**Session**: one signed-in period"),
        "{prompt_b}"
    );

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
