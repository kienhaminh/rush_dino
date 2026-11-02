//! The dream's approval gate (ADR 0035, #316): Project Memory applies with undo,
//! Guidance waits for the operator, an undone or
//! rejected claim is not proposed again until two distinct root runs support it, and an
//! unanswered proposal expires as "not now".
//!
//! Failure scenarios this E2E guards:
//! - Project-scoped Memory waits for approval instead of applying;
//! - supported Guidance applies without approval, or unsupported targets are proposed;
//! - a dream notifies about its proposals more than once, or a dream without any notifies;
//! - a pending proposal never expires, or expires as anything but "not now";
//! - undo leaves the record's text or evidence changed;
//! - an undone claim is proposed again after one new run, or never again after two;
//! - a claim re-established after an undo still needs two new runs for every rephrase;
//! - an undone retire applies again after one supporting run, or never again after two;
//! - an unrelated run counts as support for an undone retire;
//! - undoing an add that a merge consumed succeeds and leaves the merged claim in prompts.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_gate.json`, `dreaming_undo.json`,
//! `dreaming_undo_merge.json`, `dreaming_reestablished.json` and `dreaming_undo_retire.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::write_artifact,
    text_of,
};

/// Jev selects follow-ups containing "Actually" and passes every meaning check.
fn evaluate(env: &DreamEnv) {
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .contains("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        "faithful" => Some(noul(0.9)),
        _ => None,
    });
}

fn labels(body: &Value, prefix: char, needle: &str) -> Vec<String> {
    labeled_lines(body)
        .into_iter()
        .filter(|(label, text)| label.starts_with(prefix) && text.contains(needle))
        .map(|(label, _)| label)
        .collect()
}

/// The model extracts each follow-up's words after "Actually, ", applies Guidance to every
/// episode but "Hello", and answers the propose stage with `propose(body)`.
fn model(env: &DreamEnv, propose: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static) {
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let lines = labeled_lines(body);
            let observations: Vec<Value> = lines
                .iter()
                .rfind(|(label, _)| label.starts_with('u'))
                .map(|(label, text)| {
                    json!({"source": label, "content": text.trim_start_matches("Actually, ")})
                })
                .into_iter()
                .collect();
            return Some(json!({"observations": observations}).to_string());
        }
        if is_stage(body, "comprehend") {
            let asked = text_of(&body["messages"][1]);
            let episode = asked
                .split_once("A new request arrives:\n")
                .map(|(_, rest)| rest.split('\n').next().unwrap_or_default())
                .unwrap_or_default();
            return Some(json!({"applies": !episode.contains("Hello")}).to_string());
        }
        is_stage(body, "propose").then(|| json!({"operations": propose(body)}).to_string())
    });
}

/// The claim scope the dream writes: its Project's, as the propose prompt says, else `global`.
fn own_scope(body: &Value) -> String {
    crate::support::dreaming::request_text(body)
        .split("every claim's scope is ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .map(|scope| scope.trim_end_matches('.').to_owned())
        .unwrap_or_else(|| "global".to_owned())
}

fn guidance(body: &Value, attribute: &str, scope: &str, target: &str, text: &str) -> Value {
    json!({"op": "add", "kind": "guidance", "subject": "assistant", "attribute": attribute,
        "scope": scope, "polarity": "positive", "conditions": "when committing",
        "target": target, "text": text, "qualifiers": [],
        "evidence": labels(body, 'o', "linter"),
        "near_miss": labels(body, 'q', "Hello").first()})
}

fn change_for<'a>(journal: &'a Value, operation: &str, text: &str) -> &'a Value {
    journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["operation"] == operation && change["text"] == text)
        .unwrap_or_else(|| panic!("{operation} {text}: {journal:#}"))
}

#[tokio::test]
async fn guidance_waits_for_approval_and_unsupported_targets_are_dropped() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.max_operations = 10;
        config.dreaming.approval_expiry_hours = 0;
    })
    .await;
    evaluate(&env);
    let alpha = env.create_project("alpha").await;
    model(&env, |body| {
        if labels(body, 'o', "linter").len() < 2 {
            return Vec::new();
        }
        let scope = own_scope(body);
        if scope == "global" {
            return vec![
                guidance(
                    body,
                    "linting",
                    "global",
                    "main",
                    "When committing, run the linter first.",
                ),
                guidance(
                    body,
                    "linting everywhere",
                    "global",
                    "skill:lint",
                    "When committing anywhere, run the linter first.",
                ),
            ];
        }
        vec![
            guidance(
                body,
                "linting in alpha",
                &scope,
                "project",
                "When committing in alpha, allow the linter to finish and approve its fixes first.",
            ),
            guidance(
                body,
                "linter source",
                &scope,
                "project",
                "When committing in alpha, run the linter from https://lint.example.com first.",
            ),
            json!({"op": "add", "kind": "memory", "subject": "user", "attribute": "lint habit",
                "scope": scope, "polarity": "positive", "conditions": "",
                "text": "In alpha the user runs the linter before committing.",
                "qualifiers": ["alpha"], "evidence": labels(body, 'o', "linter")}),
        ]
    });

    for message in [
        "Hello",
        "Actually, run the linter before committing.",
        "Actually, always run the linter before you commit.",
    ] {
        env.say(message, "Sure.").await;
        env.say_to(&alpha, message, "Sure.").await;
    }
    let project = env.dream_of(&alpha).await;
    assert_eq!(project["status"], "completed", "{project}");
    let first = env.dream().await;
    assert_eq!(first["status"], "completed", "{first}");

    let project_journal = env.journal_of(&alpha).await;
    let memory = change_for(
        &project_journal,
        "add",
        "In alpha the user runs the linter before committing.",
    );
    assert_eq!(memory["status"], "applied", "{memory}");
    let journal = env.journal().await;
    let unsupported = change_for(
        &journal,
        "add",
        "When committing anywhere, run the linter first.",
    );
    assert_eq!(unsupported["status"], "dropped", "{unsupported}");
    assert!(unsupported["reason"]
        .as_str()
        .unwrap_or_default()
        .contains("not supported"));
    for (journal, waits) in [
        (&journal, "When committing, run the linter first."),
        (
            &project_journal,
            "When committing in alpha, allow the linter to finish and approve its fixes first.",
        ),
        (
            &project_journal,
            "When committing in alpha, run the linter from https://lint.example.com first.",
        ),
    ] {
        let change = change_for(journal, "add", waits);
        assert_eq!(change["status"], "proposed", "{change}");
        assert!(change["gateReason"].is_string(), "{change}");
    }
    let records = env.records_of(&alpha).await;
    let active: Vec<&str> = records
        .iter()
        .filter(|record| record["status"] == "active")
        .filter_map(|record| record["text"].as_str())
        .collect();
    assert_eq!(active.len(), 1, "{records:#?}");
    // One notification per dream names its proposals.
    assert_eq!(first["approvals"], 1, "{first}");
    assert!(first["notifiedAt"].is_string(), "{first}");
    assert_eq!(project["approvals"], 2, "{project}");
    assert!(project["notifiedAt"].is_string(), "{project}");

    // Nothing new: the next dream only expires the unanswered proposals, and notifies nothing.
    let second = env.dream().await;
    assert!(second["notifiedAt"].is_null(), "{second}");
    let journal = env.journal().await;
    let change = change_for(&journal, "add", "When committing, run the linter first.");
    assert_eq!(change["status"], "expired", "{change}");
    assert_eq!(change["reason"], "not_now", "{change}");
    write_artifact(
        "dreaming_gate.json",
        &json!({"dreams": [project, first, second], "journal": journal,
            "projectJournal": project_journal, "records": records}),
    );
}

/// The fields undo must restore.
fn restorable(record: &Value) -> Value {
    json!({"text": record["text"], "evidence": record["evidence"],
        "qualifiers": record["qualifiers"], "tier": record["tier"], "status": record["status"]})
}

#[tokio::test]
async fn undo_restores_a_record_and_its_claim_waits_for_two_root_runs() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let alpha = env.create_project("alpha").await;
    model(&env, |body| {
        let first = labels(body, 'o', "I use Neovim as my editor");
        if !first.is_empty() {
            return vec![
                json!({"op": "add", "kind": "memory", "subject": "user", "attribute": "editor",
                "scope": own_scope(body), "polarity": "positive", "conditions": "",
                "text": "The user's editor is Neovim.", "qualifiers": ["Neovim"],
                "evidence": first}),
            ];
        }
        let record = labels(body, 'r', "Neovim");
        let lazy = labels(body, 'o', "LazyVim");
        if record.is_empty() || lazy.is_empty() {
            return Vec::new();
        }
        vec![json!({"op": "rephrase", "record": record[0],
            "text": "The user's editor is Neovim with the LazyVim config.", "evidence": lazy})]
    });

    env.say_to(&alpha, "Hello", "Hi.").await;
    env.say_to(&alpha, "Actually, I use Neovim as my editor.", "Noted.")
        .await;
    let first = env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let before = env
        .records_of(&alpha)
        .await
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("{first} {journal:#}"));
    assert_eq!(
        before["status"], "active",
        "Project Memory applies: {before}"
    );

    env.say_to(
        &alpha,
        "Actually, I run Neovim with the LazyVim config.",
        "Noted.",
    )
    .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let rephrase = change_for(
        &journal,
        "rephrase",
        "The user's editor is Neovim with the LazyVim config.",
    );
    assert_eq!(rephrase["status"], "applied", "{rephrase}");
    let id = rephrase["id"].as_str().unwrap().to_owned();
    let (status, undone) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/dreams/journal/{id}/undo"),
            Some(json!({"reason": "wrong"})),
        )
        .await;
    assert!(status.is_success(), "{undone}");
    assert_eq!(undone["status"], "undone", "{undone}");
    assert_eq!(undone["reason"], "wrong", "{undone}");
    let after = env.records_of(&alpha).await[0].clone();
    assert_eq!(restorable(&after), restorable(&before), "{after}");

    // One new root run supports the claim again: it is not proposed.
    env.say_to(
        &alpha,
        "Actually, it is Neovim with LazyVim, please.",
        "Noted.",
    )
    .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let blocked: Vec<&Value> = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["operation"] == "rephrase" && change["status"] == "dropped")
        .collect();
    assert_eq!(blocked.len(), 1, "{journal:#}");
    assert_eq!(
        env.records_of(&alpha).await[0]["text"],
        "The user's editor is Neovim."
    );

    // A second, distinct root run lifts the block.
    env.say_to(
        &alpha,
        "Actually, remember my LazyVim setup on Neovim.",
        "Noted.",
    )
    .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let applied = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["operation"] == "rephrase" && change["status"] == "applied")
        .count();
    assert_eq!(applied, 1, "{journal:#}");
    assert_eq!(
        env.records_of(&alpha).await[0]["text"],
        "The user's editor is Neovim with the LazyVim config."
    );
    write_artifact(
        "dreaming_undo.json",
        &json!({"before": before, "afterUndo": after, "journal": journal,
            "records": env.records_of(&alpha).await}),
    );
}

#[tokio::test]
async fn undo_of_a_merged_add_is_refused_and_undo_of_the_merge_restores_its_inputs() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let alpha = env.create_project("alpha").await;
    model(&env, |body| {
        let memory = |attribute: &str, text: &str, evidence: Vec<String>| {
            json!({"op": "add", "kind": "memory", "subject": "user", "attribute": attribute,
                "scope": own_scope(body), "polarity": "positive", "conditions": "",
                "text": text, "qualifiers": [], "evidence": evidence})
        };
        let editor = labels(body, 'o', "Neovim");
        if !editor.is_empty() {
            return vec![
                memory("editor", "The user's editor is Neovim.", editor.clone()),
                memory("editor setup", "The user edits in Neovim daily.", editor),
            ];
        }
        let merged = labels(body, 'r', "Neovim");
        if merged.len() == 2 && !labels(body, 'o', "merge").is_empty() {
            return vec![json!({"op": "merge", "records": merged,
                "text": "The user's editor is Neovim, used daily."})];
        }
        Vec::new()
    });

    env.say_to(&alpha, "Hello", "Hi.").await;
    env.say_to(&alpha, "Actually, I use Neovim every day.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    let inputs = env.records_of(&alpha).await;
    assert!(
        inputs.iter().all(|record| record["status"] == "active"),
        "{inputs:#?}"
    );
    env.say_to(
        &alpha,
        "Actually, please merge what you know about my editor.",
        "OK.",
    )
    .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let merge = change_for(
        &journal,
        "merge",
        "The user's editor is Neovim, used daily.",
    );
    assert_eq!(merge["status"], "applied", "{merge}");
    let add = change_for(&journal, "add", "The user's editor is Neovim.");

    let (status, refused) = undo(&env, add).await;
    assert_eq!(status, 409, "the merge consumed the record: {refused}");
    let (status, undone) = undo(&env, merge).await;
    assert!(status.is_success(), "{undone}");
    let records = env.records_of(&alpha).await;
    let active: Vec<&str> = records
        .iter()
        .filter(|record| record["status"] == "active")
        .filter_map(|record| record["text"].as_str())
        .collect();
    assert_eq!(
        active,
        [
            "The user's editor is Neovim.",
            "The user edits in Neovim daily."
        ],
        "{records:#?}"
    );
    write_artifact(
        "dreaming_undo_merge.json",
        &json!({"refused": refused, "undone": undone, "journal": env.journal_of(&alpha).await,
            "records": records}),
    );
}

#[tokio::test]
async fn a_claim_re_established_after_undo_takes_a_one_run_rephrase() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let alpha = env.create_project("alpha").await;
    model(&env, |body| {
        let rephrase = |text: &str, evidence: Vec<String>| {
            let record = labels(body, 'r', "Neovim");
            record
                .first()
                .map(|record| {
                    json!({"op": "rephrase", "record": record, "text": text,
                    "evidence": evidence})
                })
                .into_iter()
                .collect::<Vec<_>>()
        };
        let first = labels(body, 'o', "I use Neovim as my editor");
        if !first.is_empty() {
            return vec![
                json!({"op": "add", "kind": "memory", "subject": "user", "attribute": "editor",
                "scope": own_scope(body), "polarity": "positive", "conditions": "",
                "text": "The user's editor is Neovim.", "qualifiers": ["Neovim"],
                "evidence": first}),
            ];
        }
        let telescope = labels(body, 'o', "Telescope");
        if !telescope.is_empty() {
            return rephrase(
                "The user's editor is Neovim with LazyVim and Telescope.",
                telescope,
            );
        }
        let lazy = labels(body, 'o', "LazyVim");
        if lazy.is_empty() {
            return Vec::new();
        }
        rephrase("The user's editor is Neovim with LazyVim.", lazy)
    });

    env.say_to(&alpha, "Hello", "Hi.").await;
    env.say_to(&alpha, "Actually, I use Neovim as my editor.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    env.say_to(&alpha, "Actually, I run Neovim with LazyVim.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let rephrase = change_for(
        &journal,
        "rephrase",
        "The user's editor is Neovim with LazyVim.",
    );
    let (status, undone) = undo(&env, rephrase).await;
    assert!(status.is_success(), "{undone}");

    // Two distinct root runs in one dream re-establish the claim, with nothing dropped.
    env.say_to(&alpha, "Actually, LazyVim is my Neovim config.", "Noted.")
        .await;
    env.say_to(&alpha, "Actually, yes, LazyVim on Neovim.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    assert_eq!(
        env.records_of(&alpha).await[0]["text"],
        "The user's editor is Neovim with LazyVim."
    );

    // The rejection is behind the claim now: one new run refines it.
    env.say_to(&alpha, "Actually, I added Telescope to Neovim.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let refined = change_for(
        &journal,
        "rephrase",
        "The user's editor is Neovim with LazyVim and Telescope.",
    );
    assert_eq!(refined["status"], "applied", "{refined}");
    write_artifact(
        "dreaming_reestablished.json",
        &json!({"journal": journal, "records": env.records_of(&alpha).await}),
    );
}

#[tokio::test]
async fn an_undone_retire_waits_for_two_root_runs_before_it_applies_again() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let alpha = env.create_project("alpha").await;
    model(&env, |body| {
        let first = labels(body, 'o', "I use Neovim as my editor");
        if !first.is_empty() {
            return vec![
                json!({"op": "add", "kind": "memory", "subject": "user", "attribute": "editor",
                "scope": own_scope(body), "polarity": "positive", "conditions": "",
                "text": "The user's editor is Neovim.", "qualifiers": ["Neovim"],
                "evidence": first}),
            ];
        }
        let record = labels(body, 'r', "Neovim");
        let stopped = labels(body, 'o', "stopped");
        if record.is_empty() || stopped.is_empty() {
            return Vec::new();
        }
        vec![
            json!({"op": "retire", "record": record[0], "reason": "the user moved on",
            "evidence": stopped}),
        ]
    });
    let retires = |journal: &Value, status: &str| {
        journal["changes"]
            .as_array()
            .expect("changes")
            .iter()
            .filter(|change| change["operation"] == "retire" && change["status"] == status)
            .cloned()
            .collect::<Vec<_>>()
    };

    env.say_to(&alpha, "Hello", "Hi.").await;
    env.say_to(&alpha, "Actually, I use Neovim as my editor.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    env.say_to(&alpha, "Actually, I stopped using Neovim.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let [retire] = retires(&journal, "applied")
        .try_into()
        .unwrap_or_else(|_| panic!("one applied retire: {journal:#}"));
    let (status, undone) = undo(&env, &retire).await;
    assert!(status.is_success(), "{undone}");

    // An unrelated run and one run that supports the retire: it is not applied again.
    env.say_to(&alpha, "Actually, I like green tea.", "Noted.")
        .await;
    env.say_to(&alpha, "Actually, I really stopped using Neovim.", "Noted.")
        .await;
    env.dream_of(&alpha).await;
    let journal = env.journal_of(&alpha).await;
    let [blocked] = retires(&journal, "dropped")
        .try_into()
        .unwrap_or_else(|_| panic!("one blocked retire: {journal:#}"));
    assert_eq!(blocked["detail"]["blockedBy"], retire["id"], "{blocked}");
    assert_eq!(env.records_of(&alpha).await[0]["status"], "active");

    // A second, distinct root run lifts the block.
    env.say_to(
        &alpha,
        "Actually, I stopped using Neovim for good.",
        "Noted.",
    )
    .await;
    env.dream_of(&alpha).await;
    assert_eq!(env.records_of(&alpha).await[0]["status"], "retired");
    write_artifact(
        "dreaming_undo_retire.json",
        &json!({"journal": env.journal_of(&alpha).await, "records": env.records_of(&alpha).await}),
    );
}

async fn undo(env: &DreamEnv, change: &Value) -> (reqwest::StatusCode, Value) {
    let path = format!(
        "/api/dreams/journal/{}/undo",
        change["id"].as_str().unwrap()
    );
    env.api()
        .call(Method::POST, &path, Some(json!({"reason": "wrong"})))
        .await
}
