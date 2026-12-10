//! A dream scores feedback through the active chat model or an already connected evaluator.
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    text_of,
};

fn questions(body: &Value) -> Option<Value> {
    let text = text_of(body["messages"].as_array()?.last()?);
    let input: Value = serde_json::from_str(&text).ok()?;
    input.get("questions").cloned()
}

async fn setup(home: &std::path::Path, connected: bool) -> DreamEnv {
    let env = DreamEnv::start_with(
        home,
        |config| config.agent.jev = false,
        |creds| {
            if !connected {
                creds.typesafe_api_key = None;
            }
        },
    )
    .await;
    env.respond_with(|body| {
        if let Some(specs) = questions(body) {
            let scores: serde_json::Map<_, _> = specs
                .as_object()?
                .keys()
                .map(|key| (key.clone(), json!(0.99)))
                .collect();
            return Some(Value::Object(scores).to_string());
        }
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations":[{"source":label,"content":text}]}).to_string());
        }
        is_stage(body, "propose").then(|| json!({"operations":[]}).to_string())
    });
    env.jev.answer_with(|_, _, _| Some(noul(0.99)));
    env
}

async fn check_feedback(env: &DreamEnv, message: &str) {
    env.say(message, "Understood.").await;
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let observations = env.observations(&run).await;
    assert!(
        observations
            .iter()
            .any(|o| o["content"] == message && o["provenance"] == "user"),
        "{observations:?}"
    );
}

fn bot_judgments(env: &DreamEnv) -> usize {
    env.llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| questions(body).is_some())
        .count()
}

#[tokio::test]
async fn dream_uses_the_bots_model_without_any_evaluator_credentials() {
    let home = tempfile::tempdir().unwrap();
    let env = setup(home.path(), false).await;
    env.api()
        .post(
            "/api/agents",
            json!({"name":"main","profileId":"recorded","model":"recorded-main-judge"}),
        )
        .await;
    env.say("Summarize the report.", "One long paragraph.")
        .await;
    check_feedback(&env, "Actually, those figures are monthly.").await;
    assert!(
        bot_judgments(&env) >= 2,
        "feedback selection and source attribution"
    );
    assert!(env.jev.requests.lock().unwrap().is_empty());
    assert!(env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| questions(body).is_some())
        .all(|body| body["model"] == "recorded-main-judge"));
}

#[tokio::test]
async fn a_connected_jev_is_used_automatically_and_an_outage_falls_back_to_the_bot() {
    let home = tempfile::tempdir().unwrap();
    let env = setup(home.path(), true).await;
    env.say("Summarize the report.", "One long paragraph.")
        .await;
    check_feedback(&env, "Actually, those figures are monthly.").await;
    assert!(env.jev.requests.lock().unwrap().len() >= 2);
    assert_eq!(bot_judgments(&env), 0);
    env.jev.down.store(true, Ordering::SeqCst);
    check_feedback(&env, "The revised numbers exclude refunds.").await;
    assert!(bot_judgments(&env) >= 2);
}
