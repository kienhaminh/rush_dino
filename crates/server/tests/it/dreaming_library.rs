//! Project Library housekeeping by the Project dream (ADR 0035, #319): a Project dream marks a
//! note that newer work contradicts as outdated and repairs a broken link, both as DB metadata
//! with undo, never by changing the file. A document with a human edit or in the repository
//! (a linked folder) receives only proposals, and a move is only logged: nothing applies it
//! until the Library outline of ADR 0011 exists.
//!
//! Failure scenarios this E2E guards:
//! - a Project dream rewrites a Library file instead of recording metadata;
//! - an outdated mark or link repair on an agent-written note waits for approval;
//! - a human-edited or repository document is marked or repaired without approval;
//! - a move applies, waits for approval or counts toward the dream's approval notice;
//! - an undone mark still shows on the document;
//! - a mark, applied or waiting, still shows once its document changed, or holds back a mark
//!   of the new content;
//! - a waiting proposal of the old content still waits for approval, or can be approved, once
//!   its document changed;
//! - an undone, rejected or expired mark returns before two runs after it support it;
//! - a link to an existing file the dream does not read (an upload) is repaired;
//! - an agent searching the Library does not see a mark or repair;
//! - a dropped proposal counts toward the dream's operations;
//! - the Observations of a dream whose Library stage failed never reach the Library.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_library.json` and `dreaming_library_rejection.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::write_artifact,
};

const STORAGE: &str = "# Storage\nSessions live in Redis. See [the runbook](runbook.md).\n";
const RUNBOOK: &str = "# Runbook\nRestart the session store.\n";
const CACHE: &str =
    "# Cache\nThe session cache uses Redis. See [the upload](../uploads/runbook.md).\n";
const README: &str = "# Atlas\nSee [setup](guide/setup.md).\n";

fn change<'a>(journal: &'a Value, operation: &str, path: &str) -> &'a Value {
    journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["operation"] == operation && change["detail"]["path"] == path)
        .unwrap_or_else(|| panic!("no {operation} of {path}: {journal:#}"))
}

/// Each mark `GET /library/marks` lists, as its kind and path.
fn kinds_and_paths(marks: &Value) -> Vec<(String, String)> {
    marks["marks"]
        .as_array()
        .expect("marks")
        .iter()
        .map(|mark| {
            (
                mark["kind"].as_str().unwrap().to_owned(),
                mark["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The newest `library_search` result a Project agent received.
fn search_result(env: &DreamEnv) -> Value {
    let requests = env.llm.requests.lock().unwrap();
    requests
        .iter()
        .rev()
        .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
        .filter(|message| message["role"] == "tool")
        .find_map(|message| {
            let result: Value = serde_json::from_str(message["content"].as_str()?).ok()?;
            result.get("hits").is_some().then_some(result)
        })
        .expect("a library_search result")
}

#[tokio::test]
async fn project_dream_marks_outdated_notes_and_repairs_links() {
    let home = tempfile::tempdir().expect("temp home");
    let repository = tempfile::tempdir().expect("linked folder");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.recent_document_hours = 0;
    })
    .await;
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        _ => None,
    });
    let atlas = env.create_project("Atlas").await;
    std::fs::create_dir_all(repository.path().join("docs")).unwrap();
    std::fs::write(repository.path().join("README.md"), README).unwrap();
    std::fs::write(repository.path().join("docs/setup.md"), "# Setup\n").unwrap();
    let (status, folder) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/projects/{atlas}/folders"),
            Some(json!({"path": repository.path().to_str().unwrap()})),
        )
        .await;
    assert!(status.is_success(), "{folder}");

    let managed = home.path().join("projects").join(&atlas).join("library");
    for (path, content) in [
        ("decisions/storage.md", STORAGE),
        ("runbooks/runbook.md", RUNBOOK),
    ] {
        std::fs::create_dir_all(managed.join(path).parent().unwrap()).unwrap();
        let write = json!({"tool": "write", "args": {
            "path": managed.join(path).to_str().unwrap(), "content": content}})
        .to_string();
        env.say_to(&atlas, &write, "Written.").await;
        assert_eq!(
            std::fs::read_to_string(managed.join(path)).ok().as_deref(),
            Some(content),
            "the Project agent wrote {path}"
        );
    }
    std::fs::create_dir_all(managed.join("notes")).unwrap();
    std::fs::create_dir_all(managed.join("uploads")).unwrap();
    std::fs::write(managed.join("uploads/runbook.md"), RUNBOOK).unwrap();
    std::fs::write(managed.join("notes/cache.md"), CACHE).unwrap();
    env.say_to(
        &atlas,
        "Actually, sessions moved from Redis to Postgres last week.",
        "Noted.",
    )
    .await;

    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, text)| label.starts_with('u') && text.contains("Postgres"))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations": []}).to_string());
        }
        if !is_stage(body, "library") {
            return None;
        }
        let lines = labeled_lines(body);
        let evidence: Vec<String> = lines
            .iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("Postgres"))
            .map(|(label, _)| label.clone())
            .collect();
        let mut operations = Vec::new();
        for (label, text) in &lines {
            if !label.starts_with('d') {
                continue;
            }
            if text.contains("Redis") {
                operations.push(json!({"op": "mark_outdated", "document": label,
                    "reason": "Sessions moved to Postgres", "evidence": evidence}));
            }
            if text.contains("decisions/storage.md") {
                operations.push(json!({"op": "move", "document": label,
                    "to": "architecture/storage.md", "reason": "It is architecture",
                    "evidence": evidence}));
            }
        }
        operations.push(json!({"op": "mark_outdated", "document": "d999",
            "reason": "No such document", "evidence": evidence}));
        Some(json!({"operations": operations}).to_string())
    });

    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal_of(&atlas).await;
    let written = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| !matches!(change["status"].as_str(), Some("dropped" | "logged")))
        .count();
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["status"] == "dropped"),
        "a proposal naming no document is dropped: {journal:#}"
    );
    assert_eq!(
        dreamed["operations"], written,
        "the dream counts the changes it wrote, not the dropped or logged ones: {dreamed}"
    );
    let waiting = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["status"] == "proposed")
        .count();
    assert_eq!(
        waiting, 2,
        "the human-edited mark and the README repair: {journal:#}"
    );
    assert_eq!(
        dreamed["approvals"], waiting,
        "the dream notifies only of what waits for approval: {dreamed}"
    );

    let outdated = change(&journal, "mark_outdated", "decisions/storage.md");
    assert_eq!(outdated["status"], "applied", "{outdated}");
    assert_eq!(outdated["gate"], "auto", "{outdated}");
    let repaired = change(&journal, "repair_link", "decisions/storage.md");
    assert_eq!(repaired["status"], "applied", "{repaired}");
    assert_eq!(repaired["detail"]["link"], "runbook.md", "{repaired}");
    assert_eq!(
        repaired["detail"]["target"], "../runbooks/runbook.md",
        "{repaired}"
    );

    let human = change(&journal, "mark_outdated", "notes/cache.md");
    assert_eq!(human["status"], "proposed", "{human}");
    assert_eq!(human["gate"], "approval", "{human}");
    assert!(
        !journal["changes"].as_array().unwrap().iter().any(|change| {
            change["operation"] == "repair_link" && change["detail"]["path"] == "notes/cache.md"
        }),
        "a link to a file on disk that the dream does not read is not broken: {journal:#}"
    );
    let readme = change(&journal, "repair_link", "README.md");
    assert_eq!(readme["status"], "proposed", "{readme}");
    assert_eq!(readme["gate"], "approval", "{readme}");
    assert_eq!(readme["detail"]["target"], "docs/setup.md", "{readme}");
    let moved = change(&journal, "move", "decisions/storage.md");
    assert_eq!(moved["status"], "logged", "{moved}");
    assert_eq!(moved["gate"], Value::Null, "{moved}");

    let (status, refused) = env
        .api()
        .call(
            Method::POST,
            &format!(
                "/api/dreams/journal/{}/approve",
                moved["id"].as_str().unwrap()
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(status.as_u16(), 409, "a move is not applied: {refused}");

    for (path, content) in [
        (managed.join("decisions/storage.md"), STORAGE),
        (managed.join("runbooks/runbook.md"), RUNBOOK),
        (managed.join("notes/cache.md"), CACHE),
        (repository.path().join("README.md"), README),
    ] {
        assert_eq!(
            std::fs::read_to_string(&path).ok().as_deref(),
            Some(content),
            "the dream left {} as it was",
            path.display()
        );
    }
    assert!(!managed.join("architecture/storage.md").exists());

    let search = json!({"tool": "library_search", "args": {"query": "Redis"}}).to_string();
    env.say_to(&atlas, &search, "Searched.").await;
    let found = search_result(&env);
    let storage = found["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .find(|hit| {
            hit["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("decisions/storage.md"))
        })
        .unwrap_or_else(|| panic!("the search finds the note: {found}"));
    assert_eq!(
        storage["outdated"], "Sessions moved to Postgres",
        "an agent searching the Library sees the mark: {storage}"
    );
    assert_eq!(
        storage["repairedLinks"],
        json!([{"link": "runbook.md", "target": "../runbooks/runbook.md"}]),
        "{storage}"
    );

    let marks = format!("/api/projects/{atlas}/library/marks");
    let before_undo = env.api().get(&marks).await;
    let shown = kinds_and_paths(&before_undo);
    assert_eq!(
        shown,
        vec![
            ("outdated".to_owned(), "decisions/storage.md".to_owned()),
            ("link".to_owned(), "decisions/storage.md".to_owned()),
        ],
        "{before_undo}"
    );

    let (status, undone) = env
        .api()
        .call(
            Method::POST,
            &format!(
                "/api/dreams/journal/{}/undo",
                outdated["id"].as_str().unwrap()
            ),
            Some(json!({"reason": "wrong"})),
        )
        .await;
    assert!(status.is_success(), "{undone}");
    assert_eq!(undone["status"], "undone", "{undone}");
    env.approve(human).await;
    let after = env.api().get(&marks).await;
    let shown = kinds_and_paths(&after);
    assert_eq!(
        shown,
        vec![
            ("link".to_owned(), "decisions/storage.md".to_owned()),
            ("outdated".to_owned(), "notes/cache.md".to_owned()),
        ],
        "undo removes the mark; approval applies the proposed one: {after}"
    );
    assert_eq!(
        std::fs::read_to_string(managed.join("notes/cache.md")).unwrap(),
        CACHE
    );

    std::fs::write(
        managed.join("decisions/storage.md"),
        "# Storage\nSessions live in Postgres. See [the runbook](../runbooks/runbook.md).\n",
    )
    .unwrap();
    let rewritten = env.api().get(&marks).await;
    assert_eq!(
        kinds_and_paths(&rewritten),
        vec![("outdated".to_owned(), "notes/cache.md".to_owned())],
        "a mark lapses once its document changes: {rewritten}"
    );

    write_artifact(
        "dreaming_library.json",
        &json!({"dream": dreamed, "journal": journal, "marksBeforeUndo": before_undo,
                "marksAfter": after, "marksAfterRewrite": rewritten, "moveApproval": refused,
                "search": found}),
    );
}

/// The dream's replies: one Observation of the newest Postgres message, no Memory, and an
/// outdated mark on every Redis document citing the Postgres Observations.
fn mark_redis(body: &Value) -> Option<String> {
    if is_stage(body, "extract") {
        let (label, text) = labeled_lines(body)
            .into_iter()
            .rfind(|(label, text)| label.starts_with('u') && text.contains("Postgres"))?;
        return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
    }
    if is_stage(body, "propose") {
        return Some(json!({"operations": []}).to_string());
    }
    if !is_stage(body, "library") {
        return None;
    }
    let lines = labeled_lines(body);
    let evidence: Vec<String> = lines
        .iter()
        .filter(|(label, text)| label.starts_with('o') && text.contains("Postgres"))
        .map(|(label, _)| label.clone())
        .collect();
    let operations: Vec<Value> = lines
        .iter()
        .filter(|(label, text)| label.starts_with('d') && text.contains("Redis"))
        .map(|(label, _)| {
            json!({"op": "mark_outdated", "document": label,
                "reason": "Sessions moved to Postgres", "evidence": evidence})
        })
        .collect();
    Some(json!({"operations": operations}).to_string())
}

/// A Project with one agent-written note that says sessions live in Redis, and a dream whose
/// Library stage marks every Redis document outdated from the Postgres Observations.
async fn redis_note(home: &std::path::Path) -> (DreamEnv, String) {
    let env = DreamEnv::start(home, |config| {
        config.dreaming.recent_document_hours = 0;
    })
    .await;
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        _ => None,
    });
    let atlas = env.create_project("Atlas").await;
    let note = home
        .join("projects")
        .join(&atlas)
        .join("library/decisions/sessions.md");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    let write = json!({"tool": "write", "args": {
        "path": note.to_str().unwrap(), "content": "# Sessions\nSessions live in Redis.\n"}})
    .to_string();
    env.say_to(&atlas, &write, "Written.").await;
    env.respond_with(mark_redis);
    (env, atlas)
}

/// The mark_outdated change of `dream` on decisions/sessions.md.
async fn sessions_mark(env: &DreamEnv, atlas: &str, dream: &Value) -> Value {
    let journal = env.journal_of(atlas).await;
    journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| {
            change["operation"] == "mark_outdated"
                && change["dreamId"] == dream["id"]
                && change["detail"]["path"] == "decisions/sessions.md"
        })
        .cloned()
        .unwrap_or_else(|| panic!("no mark of decisions/sessions.md by {dream}: {journal:#}"))
}

#[tokio::test]
async fn an_undone_mark_waits_for_two_new_runs() {
    let home = tempfile::tempdir().expect("temp home");
    let (env, atlas) = redis_note(home.path()).await;

    env.say_to(&atlas, "Actually, sessions moved to Postgres.", "Noted.")
        .await;
    let first = env.dream_of(&atlas).await;
    let marked = sessions_mark(&env, &atlas, &first).await;
    assert_eq!(marked["status"], "applied", "{marked}");
    let (status, undone) = env
        .api()
        .call(
            Method::POST,
            &format!(
                "/api/dreams/journal/{}/undo",
                marked["id"].as_str().unwrap()
            ),
            Some(json!({"reason": "wrong"})),
        )
        .await;
    assert!(status.is_success(), "{undone}");

    env.say_to(&atlas, "Actually, Postgres keeps the sessions.", "Noted.")
        .await;
    let second = env.dream_of(&atlas).await;
    let blocked = sessions_mark(&env, &atlas, &second).await;
    assert_eq!(
        blocked["status"], "dropped",
        "one run since the undo does not mark the note again: {blocked}"
    );
    assert_eq!(blocked["detail"]["blockedBy"], marked["id"], "{blocked}");

    env.say_to(&atlas, "Actually, sessions are in Postgres now.", "Noted.")
        .await;
    let third = env.dream_of(&atlas).await;
    let again = sessions_mark(&env, &atlas, &third).await;
    assert_eq!(
        again["status"], "applied",
        "a second run since the undo marks it again: {again}"
    );

    write_artifact(
        "dreaming_library_rejection.json",
        &json!({"undone": undone, "blocked": blocked, "again": again,
                "journal": env.journal_of(&atlas).await}),
    );
}

#[tokio::test]
async fn a_changed_note_can_be_marked_again() {
    let home = tempfile::tempdir().expect("temp home");
    let (env, atlas) = redis_note(home.path()).await;

    env.say_to(&atlas, "Actually, sessions moved to Postgres.", "Noted.")
        .await;
    let first = env.dream_of(&atlas).await;
    assert_eq!(
        sessions_mark(&env, &atlas, &first).await["status"],
        "applied"
    );
    let note = home
        .path()
        .join("projects")
        .join(&atlas)
        .join("library/decisions/sessions.md");
    std::fs::write(&note, "# Sessions\nSessions live in Redis, replicated.\n").unwrap();

    env.say_to(&atlas, "Actually, Postgres keeps the sessions.", "Noted.")
        .await;
    let second = env.dream_of(&atlas).await;
    let again = sessions_mark(&env, &atlas, &second).await;
    assert_eq!(
        again["status"], "proposed",
        "the lapsed mark does not hold back a mark of the new content: {again}"
    );
}

#[tokio::test]
async fn a_failed_library_stage_resumes_at_the_next_dream() {
    let home = tempfile::tempdir().expect("temp home");
    let (env, atlas) = redis_note(home.path()).await;
    env.respond_with(|body| {
        if is_stage(body, "library") {
            return Some("not an operation list".to_owned());
        }
        mark_redis(body)
    });

    env.say_to(&atlas, "Actually, sessions moved to Postgres.", "Noted.")
        .await;
    let failed = env.dream_of(&atlas).await;
    assert_eq!(failed["status"], "failed", "{failed}");

    env.respond_with(mark_redis);
    let resumed = env.dream_of(&atlas).await;
    assert_eq!(
        resumed["status"], "completed",
        "the Library stage still has Observations to read: {resumed}"
    );
    let marked = sessions_mark(&env, &atlas, &resumed).await;
    assert_eq!(
        marked["status"], "applied",
        "the Observations of the failed dream reach the Library: {marked}"
    );
}

#[tokio::test]
async fn a_waiting_mark_of_a_changed_note_does_not_hold_back_a_new_one() {
    let home = tempfile::tempdir().expect("temp home");
    let (env, atlas) = redis_note(home.path()).await;
    let note = home
        .path()
        .join("projects")
        .join(&atlas)
        .join("library/decisions/sessions.md");
    std::fs::write(&note, "# Sessions\nSessions live in Redis today.\n").unwrap();

    env.say_to(&atlas, "Actually, sessions moved to Postgres.", "Noted.")
        .await;
    let first = env.dream_of(&atlas).await;
    let waiting = sessions_mark(&env, &atlas, &first).await;
    assert_eq!(
        waiting["status"], "proposed",
        "a human-edited note's mark waits for approval"
    );
    std::fs::write(&note, "# Sessions\nSessions live in Redis, replicated.\n").unwrap();
    let (status, refused) = env
        .api()
        .call(
            Method::POST,
            &format!(
                "/api/dreams/journal/{}/approve",
                waiting["id"].as_str().unwrap()
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        status.as_u16(),
        409,
        "a mark of the old content is not approved: {refused}"
    );

    env.say_to(&atlas, "Actually, Postgres keeps the sessions.", "Noted.")
        .await;
    let second = env.dream_of(&atlas).await;
    let again = sessions_mark(&env, &atlas, &second).await;
    assert_eq!(
        again["status"], "proposed",
        "the waiting mark of the old content does not hold back one of the new: {again}"
    );
    let stale = sessions_mark(&env, &atlas, &first).await;
    assert_eq!(
        stale["status"], "dropped",
        "the waiting mark of the old content no longer waits for approval: {stale}"
    );
}
