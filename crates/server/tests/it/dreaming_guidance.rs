//! Approved Guidance reaches the next Epoch (ADR 0035, #315): a dream's Guidance stays out of
//! every prompt until the operator approves it, and then reaches Main from its next Epoch, in
//! the system prompt, while the current Epoch keeps its cached prefix.
//!
//! Failure scenarios this E2E guards:
//! - a proposed (unapproved) item reaches a prompt;
//! - an approved item changes the current Epoch's system prompt mid-Epoch;
//! - an approved item never reaches a later Epoch;
//! - a rejected or retired item keeps reaching Main.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_guidance.json`.
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::write_artifact,
    text_of,
};

const RULE: &str = "When writing summaries, write them in English.";
const NEAR_MISS: &str = "Translate the note into French";

fn system(request: &Value) -> String {
    text_of(&request["messages"][0])
}

/// The Epoch Main's conversation is bound to.
async fn epoch_of(env: &DreamEnv) -> String {
    env.api().get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("epoch")
        .to_owned()
}

/// The Main request that carried `message` as the user's last words.
fn request_with(env: &DreamEnv, message: &str) -> Value {
    env.llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"]
                .as_array()
                .and_then(|messages| messages.iter().rfind(|m| m["role"] == "user"))
                .is_some_and(|last| text_of(last).contains(message))
        })
        .cloned()
        .unwrap_or_else(|| panic!("no request carried {message}"))
}

#[tokio::test]
async fn approved_guidance_reaches_the_next_epoch() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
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
    env.respond_with(|body| {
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
        let cited = |needle: &str| -> Vec<String> {
            lines
                .iter()
                .filter(|(label, text)| label.starts_with('o') && text.contains(needle))
                .map(|(label, _)| label.clone())
                .collect()
        };
        let mut operations = Vec::new();
        let summaries = cited("summaries in English");
        let near_miss = lines
            .iter()
            .find(|(label, text)| label.starts_with('q') && text.contains(NEAR_MISS))
            .map(|(label, _)| label.clone());
        if !summaries.is_empty() {
            operations.push(json!({"op": "add", "kind": "guidance", "subject": "user",
                "attribute": "summary language", "scope": "global", "polarity": "positive",
                "conditions": "when writing summaries", "target": "main", "text": RULE,
                "evidence": summaries, "near_miss": near_miss}));
        }
        if !cited("forget the summary rule").is_empty() {
            let record = lines
                .iter()
                .find(|(label, text)| label.starts_with('r') && text.contains(RULE))
                .map(|(label, _)| label.clone())?;
            operations.push(json!({"op": "retire", "record": record,
                "reason": "the user withdrew it"}));
        }
        Some(json!({"operations": operations}).to_string())
    });

    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    env.api()
        .post("/api/sessions/desktop/reset", json!({}))
        .await;
    env.say("turn one", "One.").await;
    let proposed = system(&request_with(&env, "turn one"));
    let before = epoch_of(&env).await;
    assert!(
        !proposed.contains(RULE),
        "a proposal reaches no prompt: {proposed}"
    );

    let journal = env.journal().await;
    let proposal = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "add" && change["status"] == "proposed")
        .cloned()
        .expect("the proposal");
    env.approve(&proposal).await;
    env.say("turn two", "Two.").await;
    let frozen = system(&request_with(&env, "turn two"));
    assert_eq!(
        frozen, proposed,
        "the current Epoch keeps its cached prefix"
    );

    env.api()
        .post("/api/sessions/desktop/reset", json!({}))
        .await;
    env.say("turn three", "Three.").await;
    let next = system(&request_with(&env, "turn three"));
    assert!(
        next.contains(RULE),
        "approved Guidance reaches the next Epoch: {next}"
    );
    let after = epoch_of(&env).await;
    let diff = env
        .api()
        .get(&format!("/api/epochs/{before}/diff/{after}"))
        .await;
    let layer = diff["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["layer"] == "guidance")
        .unwrap_or_else(|| panic!("a guidance layer: {diff}"));
    assert_eq!(layer["changed"], true, "{diff}");
    assert!(
        layer["addedLines"]
            .as_array()
            .unwrap()
            .contains(&json!(format!("- {RULE}"))),
        "{layer}"
    );

    env.say("Actually, forget the summary rule.", "OK.").await;
    let withdrawn = env.dream().await;
    assert_eq!(withdrawn["status"], "completed", "{withdrawn}");
    let journal = env.journal().await;
    let retirement = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "retire" && change["status"] == "proposed")
        .cloned()
        .unwrap_or_else(|| panic!("the retirement: {journal:#}"));
    env.approve(&retirement).await;
    env.api()
        .post("/api/sessions/desktop/reset", json!({}))
        .await;
    env.say("turn four", "Four.").await;
    let retired = system(&request_with(&env, "turn four"));
    assert!(
        !retired.contains(RULE),
        "a retired item leaves the next Epoch: {retired}"
    );
    write_artifact(
        "dreaming_guidance.json",
        &json!({"journal": env.journal().await, "records": env.records().await,
                "nextEpochSystem": next}),
    );
}
