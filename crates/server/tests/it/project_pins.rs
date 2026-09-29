//! A Project's Pinned Documents reach every run of the Project at an Epoch
//! boundary and never exceed their cap. Production `build_app_with_state`,
//! real migrations, HMAC, a recorded LLM at the HTTP seam. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/project_pins/`.
//!
//! Failure modes this guards:
//! - the Glossary, an approved Spec's criteria or a pinned Document is missing
//!   from the Project's system prompt, or appears in another Project's;
//! - a Spec approval or a pin does not start a new Epoch;
//! - a Spec's changed sections are not pinned with its criteria;
//! - pinning a file outside the Project's Library is accepted;
//! - pinning or approving past the cap is accepted, or the text is truncated.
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
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

/// The Project context is per-turn user context alongside the PM prompt.
async fn system_prompt(h: &ToolHarness, conversation: &str) -> String {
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
                    content.contains("## Project\n")
                        || content.contains("# Pinned Project Documents")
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
    format!("{system}\n\n{context}")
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
async fn pinned_documents_reach_every_run_of_their_project() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let outside = tempfile::tempdir().expect("outside");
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
    assert!(prompt.contains("# Pinned Project Documents"), "{prompt}");
    assert!(prompt.contains("**Session**: one signed-in period"));
    let prompt_b = system_prompt(&h, &conv_b).await;
    assert!(
        !prompt_b.contains("**Session**: one signed-in period"),
        "{prompt_b}"
    );

    // An approved Spec is pinned at the next boundary, with its changed sections.
    let before = epochs(&h, &conv_a).await;
    let (status, _) = approve(&h, &a, &conv_a, "login", R1).await;
    assert_eq!(status, StatusCode::OK);
    let prompt = system_prompt(&h, &conv_a).await;
    evidence.record("pinned.r1", json!(prompt));
    assert!(
        prompt.contains(
            "### login (login r1)\n- AC-1: sessions expire after 30 minutes of inactivity."
        ),
        "{prompt}"
    );
    assert!(
        epochs(&h, &conv_a).await > before,
        "approval started no new Epoch"
    );
    let (status, _) = approve(&h, &a, &conv_a, "login", R2).await;
    assert_eq!(status, StatusCode::OK);
    let prompt = system_prompt(&h, &conv_a).await;
    evidence.record("pinned.r2", json!(prompt));
    assert!(prompt.contains("### login (login r2)"));
    assert!(prompt.contains("- AC-2: passkeys are offered first."));
    assert!(
        prompt.contains("#### scope (changed)\nPassword and passkey login."),
        "{prompt}"
    );
    assert!(!prompt.contains("#### goal"));
    assert!(!system_prompt(&h, &conv_b).await.contains("login r2"));

    // The operator pins Library files, within the cap.
    std::fs::write(managed.join("notes.md"), "Deploys happen on Tuesdays.").unwrap();
    let pins = format!("/api/projects/{a}/pins");
    let (status, pinned) = h
        .api
        .call(Method::POST, &pins, Some(json!({"path": "notes.md"})))
        .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert!(system_prompt(&h, &conv_a)
        .await
        .contains("Deploys happen on Tuesdays."));
    std::fs::write(outside.path().join("secret.md"), "not in the Library").unwrap();
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            &pins,
            Some(json!({"path": outside.path().join("secret.md").to_str().unwrap()})),
        )
        .await;
    evidence.record("pin.outside", refused.clone());
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let big = "Long reference text. ".repeat(2_000);
    std::fs::write(managed.join("big.md"), &big).unwrap();
    let (status, refused) = h
        .api
        .call(Method::POST, &pins, Some(json!({"path": "big.md"})))
        .await;
    evidence.record("pin.over_cap", refused.clone());
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let criteria: String = (1..=600)
        .map(|n| {
            format!("- AC-{n}: the report lists every account created on day {n} of the quarter.\n")
        })
        .collect();
    let huge = format!("# Report\n\n## Goal\nReport accounts.\n\n## Scope\nAll accounts.\n\n## Acceptance criteria\n{criteria}");
    let (status, refused) = approve(&h, &a, &conv_a, "report", &huge).await;
    evidence.record("approve.over_cap", refused.clone());
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let listed = h.api.get(&pins).await;
    evidence.record("pins", listed.clone());
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(1));
    assert!(listed["estimatedTokens"].as_u64().unwrap() <= listed["capTokens"].as_u64().unwrap());
    let prompt = system_prompt(&h, &conv_a).await;
    assert!(!prompt.contains("Report accounts") && !prompt.contains("Long reference text"));

    let (status, _) = h
        .api
        .call(Method::DELETE, &pins, Some(json!({"path": pinned["path"]})))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!system_prompt(&h, &conv_a)
        .await
        .contains("Deploys happen on Tuesdays."));

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_pins");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "pinned_documents_reach_every_run_of_their_project",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdirs, removed after the test",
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
            "cargo test -p rushdino-server --test it project_pins:: -- --nocapture\n".to_owned(),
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
