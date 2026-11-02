//! Project dreams (ADR 0035, #318): each Project has its own dream, which reads what the user
//! sent that Project and writes that Project's Memory and Guidance. Project Guidance reaches
//! only that Project's prompts. A Project user Observation about the user is raised to the
//! global scope without its Project; the global dream applies it once the user states it in
//! Main and proposes it, labeled with its Projects, once two Projects raise it. An Isolated
//! Project raises nothing, and what it raised before it was Isolated no longer counts.
//!
//! Failure scenarios this E2E guards:
//! - a Project dream reads nothing the user sent its Project, or reads another Project's turns;
//! - the global dream reads a request the user sent a Project as something said to Main;
//! - Project Guidance waits for approval instead of applying with undo;
//! - Project Guidance that would run a command applies without approval;
//! - Project Guidance reaches Main or another Project's Main session;
//! - Project Guidance never reaches its own Project's next Epoch;
//! - a Project dream tests Guidance in Main's prompt rather than its Project Main session's;
//! - the global dream writes Guidance scoped to a Project, which then applies without approval;
//! - Project Guidance over the Guidance budget keeps every item instead of retiring the one
//!   with the weakest evidence, with undo.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_project_guidance.json`,
//! `dreaming_project_promotion_stated.json`, `dreaming_project_promotion_two.json`,
//! `dreaming_project_promotion_same_dream.json`, `dreaming_project_promotion_proposed_stated.json`,
//! `dreaming_project_isolated.json`, `dreaming_project_isolated_later.json`,
//! `dreaming_project_global_guidance.json`,
//! `dreaming_project_command_guidance.json`, `dreaming_project_guidance_budget.json`,
//! `dreaming_project_raise_not_json.json` and `dreaming_project_hand_off.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::write_artifact,
    text_of,
};

const RULE: &str = "When committing code, keep each commit to one change.";
const COMMAND: &str = "When committing code, run cargo fmt first.";
const NEAR_MISS: &str = "Explain the parser design";

/// The system prompt of the first provider request whose last user message contains `marker`:
/// for a Project request, its Project Main session's.
fn system_with(env: &DreamEnv, marker: &str) -> String {
    let requests = env.llm.requests.lock().unwrap();
    let request = requests
        .iter()
        .find(|request| {
            request["messages"]
                .as_array()
                .and_then(|messages| messages.iter().rfind(|m| m["role"] == "user"))
                .is_some_and(|last| text_of(last).contains(marker))
        })
        .unwrap_or_else(|| panic!("no request carried {marker}"));
    text_of(&request["messages"][0])
}

/// The system prompt of the first comprehension test of Guidance `text`.
fn comprehend_system(env: &DreamEnv, text: &str) -> String {
    let requests = env.llm.requests.lock().unwrap();
    let request = requests
        .iter()
        .find(|request| {
            is_stage(request, "comprehend") && text_of(&request["messages"][1]).contains(text)
        })
        .unwrap_or_else(|| panic!("no comprehension test of {text}"));
    text_of(&request["messages"][0])
}

/// Jev reads follow-ups starting "Actually" as feedback and finds every text faithful.
fn evaluate(env: &DreamEnv) {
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
        "faithful" => Some(noul(0.9)),
        _ => None,
    });
}

/// A runtime model that extracts the user's last line, tests `text` as applying everywhere but
/// the near-miss, and proposes Guidance `text` for the Project in `scope`, citing every
/// Observation about cargo fmt.
fn propose_guidance(env: &DreamEnv, scope: String, text: &'static str) {
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "comprehend") {
            let applies = !text_of(&body["messages"][1]).contains(NEAR_MISS);
            return Some(json!({"applies": applies}).to_string());
        }
        if !is_stage(body, "propose") {
            return None;
        }
        let lines = labeled_lines(body);
        let cited: Vec<String> = lines
            .iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("cargo fmt"))
            .map(|(label, _)| label.clone())
            .collect();
        let near_miss = lines
            .iter()
            .find(|(label, text)| label.starts_with('q') && text.contains(NEAR_MISS))
            .map(|(label, _)| label.clone());
        let operations: Vec<Value> = if cited.is_empty() {
            Vec::new()
        } else {
            vec![json!({"op": "add", "kind": "guidance", "subject": "team",
                "attribute": "commit habits", "scope": scope,
                "polarity": "positive", "conditions": "when committing code",
                "target": "project", "issue": "messy commits", "text": text,
                "evidence": cited, "near_miss": near_miss})]
        };
        Some(json!({"operations": operations}).to_string())
    });
}

#[tokio::test]
async fn project_guidance_reaches_only_its_project() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let atlas = env.create_project("Atlas").await;
    let borealis = env.create_project("Borealis").await;
    let scope = format!("project:{atlas}");
    propose_guidance(&env, scope, RULE);

    ask_for_formatting(&env, &atlas).await;

    let global = env.dream().await;
    assert_eq!(global["status"], "completed", "{global}");
    assert_eq!(
        global["observations"], 0,
        "the global dream leaves what the user sent a Project to its dream: {global}"
    );
    let idle = env.dream_of(&borealis).await;
    assert_eq!(
        idle["status"], "skipped",
        "an idle Project is skipped: {idle}"
    );
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    assert_eq!(dreamed["scope"], atlas.as_str(), "{dreamed}");
    let observations = env.observations(&dreamed).await;
    assert_eq!(
        observations
            .iter()
            .filter(|observation| observation["projectId"] == atlas.as_str()
                && observation["provenance"] == "user")
            .count(),
        2,
        "the Project dream reads what the user sent its Project: {observations:#?}"
    );
    let journal = env.journal_of(&atlas).await;
    let proposal = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "add" && change["status"] == "proposed")
        .cloned()
        .unwrap_or_else(|| panic!("Project Guidance waits for approval: {journal:#}"));
    assert_eq!(proposal["gate"], "approval", "{proposal}");
    env.approve(&proposal).await;
    assert!(
        env.journal().await["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| change["operation"] != "add"),
        "the Project's change is not in the global journal"
    );

    env.api()
        .post(
            &format!("/api/sessions/project-main-{atlas}/reset"),
            json!({}),
        )
        .await;
    env.say_to(&atlas, "Commit the tests", "Committed.").await;
    let own = system_with(&env, "Commit the tests");
    assert!(
        own.contains(RULE),
        "Project Guidance reaches its Project: {own}"
    );
    env.say_to(&borealis, "Commit the map", "Committed.").await;
    let other = system_with(&env, "Commit the map");
    assert!(
        !other.contains(RULE),
        "Project Guidance never reaches another Project: {other}"
    );
    env.api()
        .post("/api/sessions/desktop/reset", json!({}))
        .await;
    env.say("Plan my week", "Planned.").await;
    let main = system_with(&env, "Plan my week");
    assert!(
        !main.contains(RULE),
        "Project Guidance never reaches Main: {main}"
    );
    let comprehended = comprehend_system(&env, RULE);
    assert!(
        main.contains("request_user_input") && !own.contains("request_user_input"),
        "request_user_input is Main's alone: {own}"
    );
    assert!(
        !comprehended.contains("request_user_input"),
        "the Project dream tests Guidance in its Project Main prompt: {comprehended}"
    );
    write_artifact(
        "dreaming_project_guidance.json",
        &json!({"dream": dreamed, "observations": observations, "journal": journal,
                "records": env.records_of(&atlas).await, "atlasSystem": own,
                "comprehendSystem": comprehended,
                "borealisSystem": other, "mainSystem": main}),
    );
}

/// Two corrections in `project` asking for cargo fmt before commits, around the near-miss.
async fn ask_for_formatting(env: &DreamEnv, project: &str) {
    env.say_to(project, "Commit the parser", "Committed.").await;
    env.say_to(
        project,
        "Actually, run cargo fmt before committing.",
        "Sure.",
    )
    .await;
    env.say_to(project, NEAR_MISS, "It is recursive descent.")
        .await;
    env.say_to(project, "Commit the lexer", "Committed.").await;
    env.say_to(
        project,
        "Actually, always run cargo fmt before committing.",
        "Sure.",
    )
    .await;
}

/// Failure scenario: Project Guidance that would run a command applies without approval.
#[tokio::test]
async fn project_guidance_with_a_command_waits_for_approval() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let atlas = env.create_project("Atlas").await;
    propose_guidance(&env, format!("project:{atlas}"), COMMAND);
    ask_for_formatting(&env, &atlas).await;

    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal_of(&atlas).await;
    let add = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "add")
        .cloned()
        .unwrap_or_else(|| panic!("the Project dream journals the add: {journal:#}"));
    assert_eq!(add["status"], "proposed", "{add}");
    assert_eq!(add["gate"], "approval", "{add}");
    assert!(
        add["gateReason"]
            .as_str()
            .is_some_and(|reason| reason.contains("cargo")),
        "the journal names the command: {add}"
    );
    let records = env.records_of(&atlas).await;
    let record = records
        .iter()
        .find(|record| record["text"] == COMMAND)
        .unwrap_or_else(|| panic!("no record {COMMAND}: {records:#?}"));
    assert_eq!(record["status"], "proposed", "{record}");

    env.api()
        .post(
            &format!("/api/sessions/project-main-{atlas}/reset"),
            json!({}),
        )
        .await;
    env.say_to(&atlas, "Commit the tests", "Committed.").await;
    let own = system_with(&env, "Commit the tests");
    assert!(
        !own.contains(COMMAND),
        "Guidance with a command stays out of the Project's prompt until approved: {own}"
    );
    write_artifact(
        "dreaming_project_command_guidance.json",
        &json!({"dream": dreamed, "journal": journal, "records": records, "atlasSystem": own}),
    );
}

const LINT: &str = "When committing code, fix every lint warning first.";

/// Failure scenario: Project Guidance is never held to the
/// Guidance budget, so it piles up in every Project prompt.
#[tokio::test]
async fn project_guidance_over_its_budget_retires_the_weakest_item() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.guidance_budget_chars = 60;
    })
    .await;
    evaluate(&env);
    let atlas = env.create_project("Atlas").await;
    let scope = format!("project:{atlas}");
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "comprehend") {
            let applies = !text_of(&body["messages"][1]).contains(NEAR_MISS);
            return Some(json!({"applies": applies}).to_string());
        }
        if !is_stage(body, "propose") {
            return None;
        }
        let lines = labeled_lines(body);
        let near_miss = lines
            .iter()
            .find(|(label, text)| label.starts_with('q') && text.contains(NEAR_MISS))
            .map(|(label, _)| label.clone());
        let mut operations = Vec::new();
        for (needle, text, attribute, issue) in [
            ("cargo fmt", RULE, "commit size", "commits mixing changes"),
            (
                "clippy",
                LINT,
                "lints before commits",
                "commits with lint warnings",
            ),
        ] {
            let cited: Vec<String> = lines
                .iter()
                .filter(|(label, line)| label.starts_with('o') && line.contains(needle))
                .map(|(label, _)| label.clone())
                .collect();
            if !cited.is_empty() {
                operations.push(json!({"op": "add", "kind": "guidance", "subject": "team",
                    "attribute": attribute, "scope": scope, "polarity": "positive",
                    "conditions": "when committing code", "target": "project",
                    "issue": issue, "text": text, "evidence": cited,
                    "near_miss": near_miss}));
            }
        }
        Some(json!({"operations": operations}).to_string())
    });

    // The formatting item has three Observations of evidence, the lint item two.
    env.say_to(&atlas, "Commit the parser", "Committed.").await;
    env.say_to(
        &atlas,
        "Actually, run cargo fmt and clippy before committing.",
        "Sure.",
    )
    .await;
    env.say_to(&atlas, "Commit the docs", "Committed.").await;
    env.say_to(&atlas, "Actually, cargo fmt every time.", "Sure.")
        .await;
    env.say_to(&atlas, NEAR_MISS, "It is recursive descent.")
        .await;
    env.say_to(&atlas, "Commit the lexer", "Committed.").await;
    env.say_to(
        &atlas,
        "Actually, always run cargo fmt and clippy before committing.",
        "Sure.",
    )
    .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal_of(&atlas).await;
    for proposal in journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["operation"] == "add" && change["status"] == "proposed")
    {
        env.approve(proposal).await;
    }
    let records = env.records_of(&atlas).await;
    let active = |records: &[Value], text: &str| {
        records
            .iter()
            .find(|record| record["text"] == text)
            .unwrap_or_else(|| panic!("no record {text}: {records:#?}"))["status"]
            == "active"
    };
    assert!(
        active(&records, RULE) && active(&records, LINT),
        "both items are active after approval: {records:#?}"
    );

    env.say_to(&atlas, "Commit the tests", "Committed.").await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let records = env.records_of(&atlas).await;
    assert!(
        active(&records, RULE) && !active(&records, LINT),
        "the weakest item retires, which brings the Project within budget: {records:#?}"
    );
    let journal = env.journal_of(&atlas).await;
    let retires: Vec<&Value> = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["operation"] == "retire")
        .collect();
    assert_eq!(retires.len(), 1, "{journal:#}");
    let retire = retires[0];
    assert_eq!(retire["status"], "applied", "{retire}");
    assert_eq!(
        retire["gate"], "auto",
        "a Project item retires with undo: {retire}"
    );
    assert!(
        retire["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("budget of 60 characters")),
        "{retire}"
    );

    env.api()
        .post(
            &format!("/api/sessions/project-main-{atlas}/reset"),
            json!({}),
        )
        .await;
    env.say_to(&atlas, "Commit the build", "Committed.").await;
    let own = system_with(&env, "Commit the build");
    assert!(
        own.contains(RULE) && !own.contains(LINT),
        "the retired item leaves the Project's prompt: {own}"
    );
    write_artifact(
        "dreaming_project_guidance_budget.json",
        &json!({"records": records, "journal": journal, "atlasSystem": own}),
    );
}

/// Failure scenario: the global dream writes Guidance scoped to a Project, which then reaches
/// that Project's prompts without approval and without the Project's dream.
#[tokio::test]
async fn the_global_dream_writes_no_project_guidance() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let atlas = env.create_project("Atlas").await;
    let scope = format!("project:{atlas}");
    let claimed = scope.clone();
    propose_guidance(&env, claimed, RULE);

    env.say("Commit the parser", "Committed.").await;
    env.say(
        "Actually, in Atlas run cargo fmt before committing.",
        "Sure.",
    )
    .await;
    env.say(NEAR_MISS, "It is recursive descent.").await;
    env.say("Commit the lexer", "Committed.").await;
    env.say(
        "Actually, in Atlas always run cargo fmt before committing.",
        "Sure.",
    )
    .await;
    let global = env.dream().await;
    assert_eq!(global["status"], "completed", "{global}");
    let journal = env.journal().await;
    let dropped = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "add")
        .cloned()
        .unwrap_or_else(|| panic!("the global dream journals the add: {journal:#}"));
    assert_eq!(dropped["status"], "dropped", "{dropped}");
    assert!(
        dropped["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(&scope)),
        "the journal says why: {dropped}"
    );
    let records = env.records().await;
    assert!(
        records.iter().all(|record| record["text"] != RULE),
        "no Project Guidance is written by the global dream: {records:#?}"
    );

    env.say_to(&atlas, "Commit the tests", "Committed.").await;
    let atlas_system = system_with(&env, "Commit the tests");
    assert!(
        !atlas_system.contains(RULE),
        "the global dream's claim never reaches the Project: {atlas_system}"
    );
    write_artifact(
        "dreaming_project_global_guidance.json",
        &json!({"dream": global, "journal": journal, "records": records,
                "atlasSystem": atlas_system}),
    );
}

const PREFERENCE: &str = "The user prefers concise replies.";

/// A runtime model that extracts the user's last line, raises what is about reply length
/// without its Project, and proposes Memory of reply length in the dream's own scope. It
/// follows the propose prompt: a claim already recorded gets its `add` again only when the
/// prompt asks for one to cite new evidence.
fn promote(env: &DreamEnv) {
    promote_with(env, Adds::One);
}

/// `promote`, proposing one `add` per cited Observation, in the order the prompt lists them.
fn promote_each(env: &DreamEnv) {
    promote_with(env, Adds::Each);
}

/// `promote`, proposing one `add` citing every Observation but the last, then one citing it.
fn promote_last_apart(env: &DreamEnv) {
    promote_with(env, Adds::LastApart);
}

#[derive(Clone, Copy)]
enum Adds {
    One,
    Each,
    LastApart,
}

fn promote_with(env: &DreamEnv, adds: Adds) {
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "raise") {
            let raised: Vec<Value> = labeled_lines(body)
                .into_iter()
                .filter(|(label, text)| label.starts_with('o') && text.contains("concise"))
                .map(|(label, _)| json!({"source": label, "content": PREFERENCE}))
                .collect();
            return Some(json!({"raised": raised}).to_string());
        }
        if !is_stage(body, "propose") {
            return None;
        }
        let text = crate::support::dreaming::request_text(body);
        let scope = text
            .split("every claim's scope is ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .map(|scope| scope.trim_end_matches('.').to_owned())
            .unwrap_or_else(|| "global".to_owned());
        let cited: Vec<String> = labeled_lines(body)
            .into_iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("concise"))
            .map(|(label, _)| label)
            .collect();
        let recorded = labeled_lines(body)
            .iter()
            .any(|(label, text)| label.starts_with('r') && text.contains("response length"));
        let cites_again = text_of(&body["messages"][0]).contains("repeat its add");
        let add = |evidence: Vec<String>| {
            json!({"op": "add", "kind": "memory", "subject": "user",
                "attribute": "reply length", "scope": scope, "polarity": "positive",
                "conditions": "", "text": PREFERENCE, "evidence": evidence})
        };
        let operations: Vec<Value> = if cited.is_empty() || (recorded && !cites_again) {
            Vec::new()
        } else {
            match adds {
                Adds::One => vec![add(cited)],
                Adds::Each => cited.into_iter().map(|label| add(vec![label])).collect(),
                Adds::LastApart if cited.len() > 1 => {
                    let mut first = cited;
                    let last = first.split_off(first.len() - 1);
                    vec![add(first), add(last)]
                }
                Adds::LastApart => vec![add(cited)],
            }
        };
        Some(json!({"operations": operations}).to_string())
    });
}

/// The global Memory record of response length, which "reply length" is an alias of.
async fn global_preference(env: &DreamEnv) -> Value {
    env.records()
        .await
        .into_iter()
        .find(|record| record["attribute"] == "response length")
        .unwrap_or_else(|| panic!("no global Memory of response length"))
}

/// The global journal's `add` of `record`.
async fn add_of(env: &DreamEnv, record: &Value) -> Value {
    env.journal().await["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "add" && change["recordId"] == record["id"])
        .cloned()
        .unwrap_or_else(|| panic!("no add of {record}"))
}

/// Failure scenarios: a Project user Observation reaches global Memory without the user
/// stating it in Main, or keeps its Project's name; stated in Main, it still waits.
#[tokio::test]
async fn project_preference_waits_until_stated_in_main() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote(&env);
    let atlas = env.create_project("Atlas").await;

    env.say_to(&atlas, "Summarize the Atlas report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let observations = env.observations(&dreamed).await;
    let raised = observations
        .iter()
        .find(|observation| observation["projectId"].is_null())
        .unwrap_or_else(|| panic!("a user Observation is raised: {observations:#?}"));
    assert_eq!(raised["content"], PREFERENCE, "{raised}");
    assert_eq!(raised["evidence"]["raisedFrom"], atlas.as_str(), "{raised}");
    let project = env.records_of(&atlas).await;
    assert!(
        project
            .iter()
            .any(|record| record["attribute"] == "response length" && record["status"] == "active"),
        "the claim is in Project Memory: {project:#?}"
    );

    let global = env.dream().await;
    assert_eq!(global["status"], "completed", "{global}");
    let waiting = global_preference(&env).await;
    assert_eq!(
        waiting["status"], "waiting",
        "raised from one Project, the claim stays out of global Memory: {waiting}"
    );

    env.say("Write the weekly note", "A long note.").await;
    env.say("Actually, keep replies concise.", "Sure.").await;
    let stated = env.dream().await;
    assert_eq!(stated["status"], "completed", "{stated}");
    let record = global_preference(&env).await;
    assert_eq!(
        record["status"], "active",
        "stated in Main, the claim is global Memory: {record}"
    );
    let add = add_of(&env, &record).await;
    assert_eq!(add["status"], "applied", "{add}");
    assert_eq!(add["gate"], "auto", "{add}");
    write_artifact(
        "dreaming_project_promotion_stated.json",
        &json!({"projectDream": dreamed, "observations": observations,
                "projectRecords": project, "record": record, "add": add}),
    );
}

/// Failure scenarios: a claim seen under two Project scopes applies without approval, or its
/// proposal does not say which Projects it comes from; stated in Main later, it still waits.
#[tokio::test]
async fn preference_seen_in_two_projects_is_proposed() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote(&env);
    let atlas = env.create_project("Atlas").await;
    let borealis = env.create_project("Borealis").await;
    for project in [&atlas, &borealis] {
        env.say_to(project, "Summarize the report", "A long summary.")
            .await;
        env.say_to(project, "Actually, keep replies concise.", "Sure.")
            .await;
        let dreamed = env.dream_of(project).await;
        assert_eq!(dreamed["status"], "completed", "{dreamed}");
        let global = env.dream().await;
        assert_eq!(global["status"], "completed", "{global}");
    }
    let record = global_preference(&env).await;
    assert_eq!(record["status"], "proposed", "{record}");
    let add = add_of(&env, &record).await;
    assert_eq!(add["status"], "proposed", "{add}");
    assert_eq!(add["gate"], "approval", "{add}");
    let names: Vec<&str> = add["detail"]["projects"]
        .as_array()
        .unwrap_or_else(|| panic!("the proposal names its Projects: {add}"))
        .iter()
        .filter_map(|project| project["name"].as_str())
        .collect();
    assert_eq!(names, ["Atlas", "Borealis"], "{add}");

    env.say("Write the weekly note", "A long note.").await;
    env.say("Actually, keep replies concise.", "Sure.").await;
    let stated = env.dream().await;
    assert_eq!(stated["status"], "completed", "{stated}");
    let applied = global_preference(&env).await;
    assert_eq!(
        applied["status"], "active",
        "once stated in Main, the proposal applies: {applied}"
    );
    let applied_add = add_of(&env, &applied).await;
    assert_eq!(applied_add["status"], "applied", "{applied_add}");
    assert_eq!(applied_add["gate"], "auto", "{applied_add}");
    write_artifact(
        "dreaming_project_promotion_two.json",
        &json!({"record": record, "add": add, "stated": applied, "statedAdd": applied_add}),
    );
}

/// Failure scenario: one dream attaches a second Project's evidence to a waiting claim and
/// then Main's statement, and the claim still waits for approval.
#[tokio::test]
async fn stated_in_main_with_a_second_project_in_one_dream_applies() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote_each(&env);
    let atlas = env.create_project("Atlas").await;
    let borealis = env.create_project("Borealis").await;
    env.say_to(&atlas, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    assert_eq!(env.dream_of(&atlas).await["status"], "completed");
    assert_eq!(env.dream().await["status"], "completed");
    assert_eq!(global_preference(&env).await["status"], "waiting");

    env.say_to(&borealis, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&borealis, "Actually, keep replies concise.", "Sure.")
        .await;
    assert_eq!(env.dream_of(&borealis).await["status"], "completed");
    env.say("Write the weekly note", "A long note.").await;
    env.say("Actually, keep replies concise.", "Sure.").await;
    let stated = env.dream().await;
    assert_eq!(stated["status"], "completed", "{stated}");
    let record = global_preference(&env).await;
    let add = add_of(&env, &record).await;
    assert_eq!(
        record["status"], "active",
        "stated in Main in the same dream, the claim applies: {record} {add}"
    );
    assert_eq!(add["status"], "applied", "{add}");
    assert_eq!(add["gate"], "auto", "{add}");
    write_artifact(
        "dreaming_project_promotion_same_dream.json",
        &json!({"dream": stated, "record": record, "add": add}),
    );
}

/// Failure scenario: one dream proposes a claim two Projects raised and then attaches Main's
/// statement to it, and the claim still waits for approval.
#[tokio::test]
async fn proposed_and_stated_in_main_in_one_dream_applies() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote_last_apart(&env);
    for name in ["Atlas", "Borealis"] {
        let project = env.create_project(name).await;
        env.say_to(&project, "Summarize the report", "A long summary.")
            .await;
        env.say_to(&project, "Actually, keep replies concise.", "Sure.")
            .await;
        assert_eq!(env.dream_of(&project).await["status"], "completed");
    }
    env.say("Write the weekly note", "A long note.").await;
    env.say("Actually, keep replies concise.", "Sure.").await;
    let stated = env.dream().await;
    assert_eq!(stated["status"], "completed", "{stated}");
    let record = global_preference(&env).await;
    let add = add_of(&env, &record).await;
    assert_eq!(
        record["status"], "active",
        "stated in Main in the dream that proposes it, the claim applies: {record} {add}"
    );
    assert_eq!(add["status"], "applied", "{add}");
    assert_eq!(add["gate"], "auto", "{add}");
    write_artifact(
        "dreaming_project_promotion_proposed_stated.json",
        &json!({"dream": stated, "record": record, "add": add}),
    );
}

/// Failure scenario: an Isolated Project's dream raises a user Observation to the global
/// scope.
#[tokio::test]
async fn an_isolated_project_raises_nothing() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote(&env);
    let atlas = env.create_project("Atlas").await;
    let (status, updated) = env
        .api()
        .call(
            Method::PATCH,
            &format!("/api/projects/{atlas}"),
            Some(json!({"isolated": true})),
        )
        .await;
    assert!(status.is_success(), "{updated}");
    let project = env.api().get(&format!("/api/projects/{atlas}")).await;
    assert_eq!(project["project"]["isolated"], true, "{project}");

    env.say_to(&atlas, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let observations = env.observations(&dreamed).await;
    assert!(
        !observations.is_empty()
            && observations
                .iter()
                .all(|observation| observation["projectId"] == atlas.as_str()),
        "an Isolated Project raises nothing: {observations:#?}"
    );
    let project_records = env.records_of(&atlas).await;
    assert!(
        project_records
            .iter()
            .any(|record| record["attribute"] == "response length" && record["status"] == "active"),
        "its Project Memory still learns: {project_records:#?}"
    );
    let global = env.dream().await;
    assert_eq!(global["status"], "completed", "{global}");
    assert_eq!(
        global["observations"], 0,
        "nothing reaches the global dream: {global}"
    );
    assert!(env.records().await.is_empty());
    write_artifact(
        "dreaming_project_isolated.json",
        &json!({"project": project, "observations": observations,
                "projectRecords": project_records, "globalDream": global}),
    );
}

/// Failure scenario: a claim an Isolated Project raised before it was Isolated still counts
/// toward promotion, so a second Project's raise proposes it for global Memory.
#[tokio::test]
async fn an_isolated_projects_earlier_raise_is_not_promoted() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    promote(&env);
    let atlas = env.create_project("Atlas").await;
    let borealis = env.create_project("Borealis").await;
    env.say_to(&atlas, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    assert_eq!(env.dream_of(&atlas).await["status"], "completed");
    assert_eq!(env.dream().await["status"], "completed");
    assert_eq!(global_preference(&env).await["status"], "waiting");

    let (status, updated) = env
        .api()
        .call(
            Method::PATCH,
            &format!("/api/projects/{atlas}"),
            Some(json!({"isolated": true})),
        )
        .await;
    assert!(status.is_success(), "{updated}");
    env.say_to(&borealis, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&borealis, "Actually, keep replies concise.", "Sure.")
        .await;
    assert_eq!(env.dream_of(&borealis).await["status"], "completed");
    let global = env.dream().await;
    assert_eq!(global["status"], "completed", "{global}");
    let record = global_preference(&env).await;
    let journal = env.journal().await;
    assert_eq!(
        record["status"], "waiting",
        "with Atlas Isolated, only Borealis raised the claim: {record} {journal:#}"
    );
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| change["gate"] != "approval"),
        "nothing is proposed for approval: {journal:#}"
    );
    write_artifact(
        "dreaming_project_isolated_later.json",
        &json!({"dream": global, "record": record, "journal": journal}),
    );
}

/// Failure scenario: a raise reply that is not JSON raises nothing, and the dream moves its
/// checkpoint past the Observation it should have raised.
#[tokio::test]
async fn a_raise_reply_that_is_not_json_defers_the_dream() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "raise") {
            return Some("{\"raised\": [{\"source\": \"o1\", \"content\": \"The user".to_owned());
        }
        is_stage(body, "propose").then(|| json!({"operations": []}).to_string())
    });
    let atlas = env.create_project("Atlas").await;

    env.say_to(&atlas, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(
        dreamed["status"], "deferred",
        "a truncated raise reply defers the dream: {dreamed}"
    );
    write_artifact(
        "dreaming_project_raise_not_json.json",
        &json!({"dream": dreamed}),
    );
}

/// Failure scenarios: the Project dream skips work Main handed its Project, or reads Main's
/// words in the Project Main session as the user's.
#[tokio::test]
async fn the_project_dream_reads_work_main_hands_off() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body).into_iter().last()?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        is_stage(body, "propose").then(|| json!({"operations": []}).to_string())
    });
    let atlas = env.create_project("Atlas").await;

    env.hand_off(&atlas, "Draft the release notes").await;
    env.hand_off(&atlas, "Actually, list breaking changes first.")
        .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(
        dreamed["status"], "completed",
        "the Project dream reads what Main handed its Project: {dreamed}"
    );
    let observations = env.observations(&dreamed).await;
    let relayed = observations
        .iter()
        .find(|observation| {
            observation["content"]
                .as_str()
                .is_some_and(|content| content.contains("breaking changes first"))
        })
        .unwrap_or_else(|| panic!("the Project dream reads Main's correction: {observations:#?}"));
    assert_eq!(
        relayed["provenance"], "agent",
        "Main's words are not the user's: {relayed}"
    );
    assert_eq!(relayed["projectId"], atlas.as_str(), "{relayed}");
    write_artifact(
        "dreaming_project_hand_off.json",
        &json!({"dream": dreamed, "observations": observations}),
    );
}
