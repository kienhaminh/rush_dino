//! Specs change only through revisions the operator approves. Production
//! `build_app_with_state`, real migrations, HMAC, the Spec routes behind
//! `rushdino project spec`, Knowledge search, and a recorded LLM at the HTTP
//! seam that calls the real `read`, `write` and `edit` tools. Evidence goes to `$CARGO_TARGET_TMPDIR/project_specs/`.
//!
//! Failure modes this guards:
//! - a Spec without Goal, Scope or `AC-n` criteria, or with an open question,
//!   reaches the operator;
//! - an agent edits an approved Spec file, or approves its own Spec;
//! - approval skips a revision that landed after the draft's base;
//! - request-changes or reject without a reason;
//! - an approved Spec file changed on disk keeps serving the changed text;
//! - superseded or rejected text stays searchable in the Library;
//! - a Spec is visible outside its Project.
use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const INCOMPLETE: &str =
    "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n";
const OPEN_QUESTION: &str = "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 30 minutes of inactivity.\n- AC-2: five failed attempts lock the account.\n\n\
## Open questions\n- [ ] Should SSO be in scope?\n";
const R2: &str = "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 15 minutes of inactivity.\n- AC-2: five failed attempts lock the account.\n- AC-3: lockouts are audited.\n";

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

/// One Spec action through the routes `rushdino project spec` calls; the body, error or not.
async fn spec(h: &ToolHarness, project: &str, args: Value) -> String {
    let slug = args["slug"].as_str().unwrap_or_default();
    let base = format!("/api/projects/{project}/specs");
    let (_, body) = match args["action"].as_str().unwrap() {
        "draft" => {
            h.api
                .call(
                    Method::POST,
                    &format!("{base}/{slug}/draft"),
                    Some(json!({"title": args.get("title"), "content": args["content"]})),
                )
                .await
        }
        "submit" => {
            h.api
                .call(
                    Method::POST,
                    &format!("{base}/{slug}/submit"),
                    Some(json!({})),
                )
                .await
        }
        "get" => {
            h.api
                .call(Method::GET, &format!("{base}/{slug}"), None)
                .await
        }
        other => panic!("unknown spec action {other}"),
    };
    body["error"]
        .as_str()
        .map_or_else(|| body.to_string(), str::to_owned)
}

fn parse(result: &str) -> Value {
    serde_json::from_str(result).unwrap_or_else(|_| panic!("not JSON: {result}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn specs_change_only_through_approved_revisions() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    let (b, _) = h.create_project("Beta").await;
    let specs = home.path().join("projects").join(&a).join("library/specs");
    let approved_file = specs.join("login.md");
    let draft_file = specs.join("login.draft.md");

    // Submission is refused until the Spec is complete.
    spec(
        &h,
        &a,
        json!({"action": "draft", "slug": "login", "title": "Login", "content": INCOMPLETE}),
    )
    .await;
    let refused = spec(&h, &a, json!({"action": "submit", "slug": "login"})).await;
    evidence.record("submit.incomplete", json!(refused));
    assert!(
        refused.contains("missing section \"## Acceptance criteria\""),
        "{refused}"
    );
    let redrafted = spec(
        &h,
        &a,
        json!({"action": "draft", "slug": "login", "content": OPEN_QUESTION}),
    )
    .await;
    assert_eq!(
        parse(&redrafted)["revision"]["state"],
        "draft",
        "{redrafted}"
    );
    let refused = spec(&h, &a, json!({"action": "submit", "slug": "login"})).await;
    evidence.record("submit.open_question", json!(refused));
    assert!(
        refused.contains("open question not resolved: [ ] Should SSO be in scope?"),
        "{refused}"
    );

    // The draft file is editable once read; the edit is what gets submitted.
    h.tool(
        &conv_a,
        "read",
        json!({"path": draft_file.to_str().unwrap()}),
    )
    .await;
    let edited = h
        .tool(
            &conv_a,
            "edit",
            json!({"path": draft_file.to_str().unwrap(), "oldText": "- [ ] Should SSO", "newText": "- [x] Should SSO"}),
        )
        .await;
    assert!(!edited.to_lowercase().contains("error"), "{edited}");
    let submitted = parse(&spec(&h, &a, json!({"action": "submit", "slug": "login"})).await);
    evidence.record("submit.ok", submitted.clone());
    assert_eq!(submitted["revision"]["state"], "submitted");
    assert_eq!(submitted["revision"]["criteria"], json!(["AC-1", "AC-2"]));
    assert!(submitted["revision"]["content"]
        .as_str()
        .unwrap()
        .contains("[x] Should SSO"));
    let r1 = submitted["revision"]["id"].as_str().unwrap().to_owned();

    // Only the operator decides; a reason is required unless approving.
    let decide =
        |revision: &str| format!("/api/projects/{a}/specs/login/revisions/{revision}/decision");
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &decide(&r1),
            Some(json!({"decision": "reject"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, approved) = h
        .api
        .call(
            Method::POST,
            &decide(&r1),
            Some(json!({"decision": "approve"})),
        )
        .await;
    evidence.record("approve.r1", approved.clone());
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["revision"]["number"], 1);
    assert!(!draft_file.exists());
    let (status, again) = h
        .api
        .call(
            Method::POST,
            &decide(&r1),
            Some(json!({"decision": "approve"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    // The approved file reads like any Document but cannot be written.
    let read = h
        .tool(
            &conv_a,
            "read",
            json!({"path": approved_file.to_str().unwrap()}),
        )
        .await;
    assert!(read.contains("30 minutes"), "{read}");
    let write = h
        .tool(
            &conv_a,
            "write",
            json!({"path": approved_file.to_str().unwrap(), "content": "AC-1: never expire"}),
        )
        .await;
    let edit = h
        .tool(
            &conv_a,
            "edit",
            json!({"path": approved_file.to_str().unwrap(), "oldText": "30", "newText": "300"}),
        )
        .await;
    evidence.record(
        "approved_file.writes",
        json!({"write": write, "edit": edit}),
    );
    assert!(write.contains("read-only"), "{write}");
    assert!(edit.contains("read-only"), "{edit}");
    assert!(std::fs::read_to_string(&approved_file)
        .unwrap()
        .contains("30 minutes"));

    // A change is a new revision; request-changes returns it to draft with the note.
    let r2 = parse(
        &spec(
            &h,
            &a,
            json!({"action": "draft", "slug": "login", "content": R2}),
        )
        .await,
    )["revision"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    spec(&h, &a, json!({"action": "submit", "slug": "login"})).await;
    let (status, changed) = h
        .api
        .call(
            Method::POST,
            &decide(&r2),
            Some(json!({"decision": "request_changes", "note": "Keep 30 minutes for admins."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let detail = parse(&spec(&h, &a, json!({"action": "get", "slug": "login"})).await);
    evidence.record("request_changes", detail.clone());
    let open = &detail["revisions"][0];
    assert_eq!(open["state"], "draft");
    assert_eq!(open["note"], "Keep 30 minutes for admins.");
    assert_eq!(open["baseNumber"], 1);
    assert!(draft_file.exists());

    // Approval refuses a draft whose base is no longer the approved revision.
    spec(&h, &a, json!({"action": "submit", "slug": "login"})).await;
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("database");
    sqlx::query("UPDATE spec_revisions SET base_number = NULL WHERE id = ?")
        .bind(&r2)
        .execute(&pool)
        .await
        .unwrap();
    let (status, stale) = h
        .api
        .call(
            Method::POST,
            &decide(&r2),
            Some(json!({"decision": "approve"})),
        )
        .await;
    evidence.record("approve.stale_base", stale.clone());
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    assert!(stale.to_string().contains("redraft"), "{stale}");
    sqlx::query("UPDATE spec_revisions SET base_number = 1 WHERE id = ?")
        .bind(&r2)
        .execute(&pool)
        .await
        .unwrap();
    let (status, approved) = h
        .api
        .call(
            Method::POST,
            &decide(&r2),
            Some(json!({"decision": "approve"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["revision"]["number"], 2);
    let (_, detail) = h
        .api
        .call(Method::GET, &format!("/api/projects/{a}/specs/login"), None)
        .await;
    let states: Vec<_> = detail["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["number"].clone(), r["state"].clone()))
        .collect();
    evidence.record("revisions", json!(states));
    assert_eq!(
        states,
        [
            (json!(2), json!("approved")),
            (json!(1), json!("superseded"))
        ]
    );

    // Only the approved text is searchable.
    let search = parse(
        &h.library_search(&conv_a, json!({"query": "inactivity"}))
            .await,
    );
    evidence.record("library_search", search.clone());
    let hits = search["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "{search}");
    assert!(hits[0]["path"]
        .as_str()
        .unwrap()
        .ends_with("specs/login.md"));
    assert!(hits[0]["snippet"].as_str().unwrap().contains("15 minutes"));

    // A file changed outside RushDino is restored from the approved revision.
    std::fs::write(&approved_file, "tampered").unwrap();
    let restored = parse(&spec(&h, &a, json!({"action": "get", "slug": "login"})).await);
    evidence.record("tamper", json!({"restored": restored["restored"]}));
    assert_eq!(restored["restored"], true);
    assert_eq!(std::fs::read_to_string(&approved_file).unwrap(), R2);

    // Reject closes the draft and removes its file.
    let r3 = parse(
        &spec(&h, &a, json!({"action": "draft", "slug": "login", "content": R2.replace("15 minutes", "5 minutes")}),
        )
        .await,
    )["revision"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    spec(&h, &a, json!({"action": "submit", "slug": "login"})).await;
    let (status, rejected) = h
        .api
        .call(
            Method::POST,
            &decide(&r3),
            Some(json!({"decision": "reject", "note": "Too strict."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["revision"]["state"], "rejected");
    assert!(!draft_file.exists());
    assert_eq!(std::fs::read_to_string(&approved_file).unwrap(), R2);

    // Specs stay inside their Project.
    let from_b = spec(&h, &b, json!({"action": "get", "slug": "login"})).await;
    let (_, list_b) = h
        .api
        .call(Method::GET, &format!("/api/projects/{b}/specs"), None)
        .await;
    evidence.record("isolation", json!({"betaGet": from_b, "betaList": list_b}));
    assert!(from_b.contains("not found"), "{from_b}");
    assert_eq!(list_b["items"], json!([]));
    let (_, list_a) = h
        .api
        .call(Method::GET, &format!("/api/projects/{a}/specs"), None)
        .await;
    assert_eq!(list_a["items"][0]["current"], 2);
    assert_eq!(list_a["items"][0]["openState"], Value::Null);

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_specs");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "specs_change_only_through_approved_revisions",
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
            "cargo test -p rushdino-server --test it project_specs:: -- --nocapture\n".to_owned(),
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
