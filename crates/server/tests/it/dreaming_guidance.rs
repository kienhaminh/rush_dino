//! Dreaming stores eligible Guidance for retrieval. Active and retired items must stay
//! out of the live system prompt, and rephrases must rely on the user's own words.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_guidance.json`, `dreaming_guidance_rephrase.json`
//! and `dreaming_guidance_raised_rephrase.json`.
use std::sync::Arc;

use rushdino_agent::observations::{
    Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
};
use serde_json::{json, Value};

use crate::support::{
    dreaming::{
        is_stage, labeled_lines, noul, request_text, DreamEnv, EDITOR_MODEL, MAIN_MODEL,
        WRITER_MODEL,
    },
    server::{open_db, wait_until, write_artifact},
    text_of,
};

const RULE: &str = "When writing summaries, write them in English.";
const NEAR_MISS: &str = "Translate the note into French";
const SPANISH: &str = "When writing summaries, write them in Spanish.";

fn system(request: &Value) -> String {
    text_of(&request["messages"][0])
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

/// Jev selects follow-ups starting with "Actually" and passes every meaning check. The model
/// extracts the user's last line and each quoted line, adds
/// the summary rule, retires it when asked, and rephrases it to Spanish when an Observation
/// says so.
fn model(env: &DreamEnv) {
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
            let mut observations = vec![json!({"source": label, "content": text})];
            for (label, text) in labeled_lines(body) {
                if label.starts_with('q') {
                    observations.push(json!({"source": label, "content": text}));
                }
            }
            return Some(json!({"observations": observations}).to_string());
        }
        if is_stage(body, "raise") {
            let raised: Vec<Value> = labeled_lines(body)
                .into_iter()
                .filter(|(label, text)| label.starts_with('o') && text.contains("Spanish"))
                .map(
                    |(label, _)| json!({"source": label, "content": "Write summaries in Spanish."}),
                )
                .collect();
            return Some(json!({"raised": raised}).to_string());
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
                "reason": "the user withdrew it", "evidence": cited("forget the summary rule")}));
        }
        let spanish = cited("Spanish");
        let rule = lines
            .iter()
            .find(|(label, text)| label.starts_with('r') && text.contains(RULE))
            .map(|(label, _)| label.clone());
        if let (Some(record), false) = (rule, spanish.is_empty()) {
            operations.push(json!({"op": "rephrase", "record": record, "text": SPANISH,
                "evidence": spanish, "near_miss": near_miss}));
        }
        Some(json!({"operations": operations}).to_string())
    });
}

#[tokio::test]
async fn applied_guidance_is_not_injected_into_the_next_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    model(&env);

    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
    env.say("turn one", "One.").await;
    let current = system(&request_with(&env, "turn one"));
    assert!(!current.contains(RULE), "{current}");
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal().await;
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["operation"] == "add" && change["status"] == "applied"),
        "the Dreamer applies the item: {journal:#}"
    );
    env.say("turn two", "Two.").await;
    let next = system(&request_with(&env, "turn two"));
    assert!(
        !next.contains(RULE),
        "applied guidance stays out of the system prompt: {next}"
    );

    env.say("Actually, forget the summary rule.", "OK.").await;
    let withdrawn = env.dream().await;
    assert_eq!(withdrawn["status"], "completed", "{withdrawn}");
    let journal = env.journal().await;
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["operation"] == "retire" && change["status"] == "applied"),
        "the retirement applies: {journal:#}"
    );
    env.say("turn three", "Three.").await;
    let retired = system(&request_with(&env, "turn three"));
    assert!(
        !retired.contains(RULE),
        "a retired item leaves immediately on the next turn: {retired}"
    );
    write_artifact(
        "dreaming_guidance.json",
        &json!({"journal": env.journal().await, "records": env.records().await,
                "nextSystem": next}),
    );
}

#[tokio::test]
async fn a_rephrase_of_guidance_never_rests_on_third_party_words() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    model(&env);
    applied_rule(&env).await;

    env.say(
        "Actually, Bob sent this:\n> Bob: write summaries in Spanish",
        "Noted.",
    )
    .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal().await;
    let rephrase = dropped_rephrase(&journal, "only on user or system");
    let records = env.records().await;
    assert_eq!(records[0]["text"], RULE, "{records:#?}");
    write_artifact(
        "dreaming_guidance_rephrase.json",
        &json!({"journal": journal, "records": records, "rephrase": rephrase}),
    );
}

/// The journal's one rephrase, which must be dropped for `reason`.
fn dropped_rephrase(journal: &Value, reason: &str) -> Value {
    let rephrase = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["operation"] == "rephrase")
        .cloned()
        .unwrap_or_else(|| panic!("the rephrase: {journal:#}"));
    assert_eq!(rephrase["status"], "dropped", "{rephrase}");
    assert!(
        rephrase["reason"]
            .as_str()
            .is_some_and(|why| why.contains(reason)),
        "{rephrase}"
    );
    rephrase
}

/// Teaches the summary rule from two episodes and a near-miss; the Dreamer applies it.
async fn applied_rule(env: &DreamEnv) {
    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
    assert_eq!(env.dream().await["status"], "completed");
    let journal = env.journal().await;
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["operation"] == "add" && change["status"] == "applied"),
        "the rule applies: {journal:#}"
    );
}

#[tokio::test]
async fn unsupported_guidance_targets_are_dropped_with_their_target_in_the_journal() {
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
            let (label, text) = labeled_lines(body).into_iter().rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations":[{"source":label,"content":text}]}).to_string());
        }
        if is_stage(body, "propose") {
            let evidence: Vec<_> = labeled_lines(body).into_iter().filter(|(label, _)| label.starts_with('o')).map(|(label, _)| label).collect();
            let mut operations: Vec<_> = ["agent:writer", "skill:review", "tool:bash", "user_preferences"].into_iter().map(|target| json!({"op":"add", "kind":"guidance", "subject":"user", "attribute":target, "scope":"global", "polarity":"positive", "conditions":"when writing summaries", "target":target, "text":RULE, "evidence":evidence})).collect();
            operations.push(json!({"op":"add", "kind":"guidance", "subject":"user", "attribute":"team scope", "scope":"target:writer", "polarity":"positive", "conditions":"when writing summaries", "target":"team", "text":RULE, "evidence":evidence}));
            return Some(json!({"operations":operations}).to_string());
        }
        None
    });
    env.say("Summarize the meeting", "A summary.").await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal().await;
    let changes = journal["changes"].as_array().unwrap();
    for target in ["skill:review", "tool:bash", "user_preferences"] {
        assert!(
            changes.iter().any(|change| change["operation"] == "add"
                && change["status"] == "dropped"
                && change["reason"].as_str().is_some_and(
                    |reason| reason.contains(target) && reason.contains("not supported")
                )),
            "{target}: {journal}"
        );
    }
    assert!(
        changes.iter().any(|change| {
            change["operation"] == "add"
                && change["status"] == "dropped"
                && change["reason"].as_str().is_some_and(|reason| {
                    reason.contains("team Guidance requires global claim scope")
                })
        }),
        "{journal}"
    );
    assert!(
        changes.iter().any(|change| change["operation"] == "add"
            && change["status"] == "dropped"
            && change["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("unknown bot writer"))),
        "agent:writer: {journal}"
    );
    write_artifact(
        "dreaming_unsupported_guidance.json",
        &json!({"journal":journal, "records":env.records().await}),
    );
}

/// A preference stays pending until the judge finds sufficient support, and private
/// wording fails the source review even after two independent corrections.
#[tokio::test]
async fn collective_guidance_waits_for_two_bots_and_stays_out_of_live_prompts() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.api()
        .post(
            "/api/agents",
            json!({"name":"main", "profileId":"recorded", "model":MAIN_MODEL}),
        )
        .await;
    for (name, model) in [("writer", WRITER_MODEL), ("editor", EDITOR_MODEL)] {
        env.api()
            .post(
                "/api/agents",
                json!({
                    "name":name, "description":"Reviews drafts", "systemPrompt":"Review drafts.",
                    "inboxEnabled":true, "greet":false, "create":true,
                    "profileId":"recorded", "model":model
                }),
            )
            .await;
    }
    env.jev.answer_with(|name, _, state| match name {
        "faithful" => Some(noul(0.9)),
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Actually, write summaries")
            {
                0.9
            } else {
                0.05
            },
        )),
        "team_nomination" => Some(noul(
            if state["rule"].as_str().unwrap_or_default().contains("Alice") {
                0.05
            } else {
                0.95
            },
        )),
        "team_lesson" => Some(noul(
            if state["sources"]
                .as_array()
                .is_none_or(|sources| sources.len() < 2)
                || state["rule"].as_str().unwrap_or_default().contains("Alice")
            {
                0.05
            } else {
                0.95
            },
        )),
        _ => None,
    });
    env.respond_with(|body| {
        if is_stage(body, "team-synthesis") {
            return Some(json!({"text":RULE}).to_string());
        }
        if system(body).starts_with("Generate hypothetical requests using only the supplied") {
            return Some(json!({"positive":"Summarize a report", "negative":NEAR_MISS}).to_string());
        }
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body).into_iter().rfind(|(label, text)| label.starts_with('u') && text.contains("summaries in English"))?;
            return Some(json!({"observations":[{"source":label, "kind":"correction", "content":text}]}).to_string());
        }
        if is_stage(body, "comprehend") {
            return Some(
                json!({"applies": !text_of(&body["messages"][1]).contains(NEAR_MISS)}).to_string(),
            );
        }
        if is_stage(body, "propose") {
            let lines = labeled_lines(body);
            let evidence: Vec<_> = lines
                .iter()
                .filter(|(label, text)| {
                    label.starts_with('o') && text.contains("summaries in English")
                })
                .map(|(label, _)| label.clone())
                .collect();
            let near_miss = lines
                .iter()
                .find(|(label, text)| label.starts_with('q') && text.contains(NEAR_MISS))
                .map(|(label, _)| label.clone());
            let private: Vec<_> = lines.iter().filter(|(label, text)| label.starts_with('o') && text.contains("Alice's private"))
                .map(|(label, _)| label.clone()).collect();
            let mut operations = if evidence.is_empty() {
                vec![]
            } else {
                vec![json!({
                    "op":"add", "kind":"guidance", "subject":"user", "attribute":"summary language",
                    "scope":"global", "polarity":"positive", "conditions":"when writing summaries",
                    "target":"team", "text":RULE, "evidence":evidence, "near_miss":near_miss
                })]
            };
            if !private.is_empty() {
                operations.push(json!({"op":"add", "kind":"guidance", "subject":"user", "attribute":"private report label",
                    "scope":"global", "polarity":"positive", "conditions":"when writing summaries", "target":"team",
                    "text":"When writing summaries, use Alice's private label.", "evidence":private, "near_miss":near_miss}));
                if body["model"] == EDITOR_MODEL {
                    operations.push(json!({"op":"add", "kind":"memory", "subject":"reports", "attribute":"label",
                        "scope":"global", "polarity":"positive", "conditions":"", "target":"team",
                        "text":"Reports use a label.", "evidence": private}));
                }
            }
            return Some(json!({"operations":operations}).to_string());
        }
        None
    });
    env.say(NEAR_MISS, "Translated.").await;
    let store = ObservationStore::new(Arc::new(open_db(home.path()).await));
    for (bot, request) in [
        ("main", "Summarize the first report"),
        ("editor", "Summarize the second report"),
    ] {
        source_exchange(&env, home.path(), bot, request).await;
        let correction = if bot == "editor" {
            "Actually, write summaries in English. Editor-only detail: quarterly."
        } else {
            "Actually, write summaries in English."
        };
        source_exchange(&env, home.path(), bot, correction).await;
        let dream = env.dream().await;
        assert_eq!(dream["status"], "completed", "{dream}");
        let observations = env.observations(&dream).await;
        let expected_conversation = if bot == "main" {
            "desktop".to_owned()
        } else {
            let pool = open_db(home.path()).await;
            let id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug=?1")
                .bind(bot)
                .fetch_one(&pool)
                .await
                .unwrap();
            format!("inbox-{id}")
        };
        assert!(
            observations
                .iter()
                .any(|observation| observation["content"] == correction
                    && observation["provenance"] == "user"
                    && observation["evidence"]["conversationId"] == expected_conversation
                    && observation["evidence"]["userMessageId"]
                        .as_str()
                        .is_some_and(|id| bot == "main" || id.starts_with("inbox-user:"))),
            "{bot}: {observations:#?}"
        );
        if bot == "main" {
            env.say("before collective evidence", "OK.").await;
            assert!(!system(&request_with(&env, "before collective evidence")).contains(RULE));
            assert!(env
                .records()
                .await
                .iter()
                .any(|r| r["target"] == "team" && r["status"] == "waiting" && r["text"] == RULE));
        }
    }
    let requests = env.llm.requests.lock().unwrap().clone();
    for request in requests.iter().filter(|request| {
        request["model"] == MAIN_MODEL && request_text(request).contains("[dreaming:")
    }) {
        assert!(
            !request_text(request).contains("Editor-only detail: quarterly"),
            "peer-only detail reached Main's dreaming model: {request}"
        );
    }
    let synthesis: Vec<_> = requests
        .iter()
        .filter(|request| is_stage(request, "team-synthesis"))
        .collect();
    assert!(
        !synthesis.is_empty(),
        "team rule was not synthesized: {requests:#?}"
    );
    assert!(
        synthesis
            .iter()
            .all(|request| request["model"] == MAIN_MODEL),
        "team synthesis used another bot's model: {synthesis:#?}"
    );
    let shared_examples: Vec<_> = requests
        .iter()
        .filter(|request| {
            system(request).starts_with(
                "Generate hypothetical requests using only the supplied shared guidance.",
            )
        })
        .collect();
    assert!(
        !shared_examples.is_empty(),
        "team examples were not generated: {requests:#?}"
    );
    for request in shared_examples {
        assert_eq!(request["model"], MAIN_MODEL, "{request}");
        assert_eq!(text_of(&request["messages"][1]), RULE, "{request}");
        assert!(
            !request_text(request).contains("Summarize the second report"),
            "{request}"
        );
    }
    for request in requests
        .iter()
        .filter(|request| is_stage(request, "comprehend"))
    {
        assert!(
            !request_text(request).contains("Summarize the second report"),
            "raw peer request reached team comprehension: {request}"
        );
    }
    let records = env.records().await;
    let shared: Vec<_> = records
        .iter()
        .filter(|record| record["text"] == RULE && record["target"] == "team")
        .collect();
    assert_eq!(shared.len(), 1, "{records:#?}");
    assert_eq!(shared[0]["status"], "active", "{records:#?}");
    assert_eq!(shared[0]["claimScope"], "global", "{records:#?}");
    assert_eq!(shared[0]["memoryScope"], "general", "{records:#?}");

    env.say("main collective probe", "OK.").await;
    let main = system(&request_with(&env, "main collective probe"));
    assert!(!main.contains(RULE), "{main}");
    const PEER_PROBE: &str = "peer collective probe";
    env.api()
        .post("/api/agents/writer/assign", json!({"message": PEER_PROBE}))
        .await;
    let peer = wait_until("peer provider request", || async {
        env.llm
            .requests
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|request| {
                request["messages"].as_array().is_some_and(|messages| {
                    messages
                        .iter()
                        .any(|message| text_of(message).contains(PEER_PROBE))
                })
            })
            .map(system)
    })
    .await;
    assert!(!peer.contains(RULE), "{peer}");
    let checked = env.jev.requests.lock().unwrap().iter().any(|request| {
        request["questions"].get("team_lesson").is_some()
            && request["state"]["rule"] == RULE
            && request["state"]["sources"]
                .as_array()
                .is_some_and(|sources| sources.len() == 2)
    });
    assert!(
        checked,
        "the shared rule and both sources must be judged for generalizability"
    );
    let judgments = env.jev.requests.lock().unwrap().clone();
    assert!(
        judgments
            .iter()
            .filter(|request| request["questions"].get("team_lesson").is_some())
            .all(|request| !request["state"]
                .to_string()
                .contains("Editor-only detail: quarterly")),
        "peer-only detail reached team admission: {judgments:#?}"
    );

    for (bot, request) in [
        ("main", "Summarize Alice's draft"),
        ("editor", "Summarize Alice's notes"),
    ] {
        let (conversation, reply_id) = source_exchange(&env, home.path(), bot, request).await;
        store
            .append(NewObservation {
                source_id: format!("private-{bot}"),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: "Actually, use Alice's private label.".into(),
                evidence: Evidence {
                    agent_id: Some(
                        sqlx::query_scalar::<_, String>("SELECT id FROM bots WHERE slug=?1")
                            .bind(bot)
                            .fetch_one(&open_db(home.path()).await)
                            .await
                            .unwrap(),
                    ),
                    conversation_id: Some(conversation),
                    message_id: Some(reply_id),
                    ..Evidence::default()
                },
            })
            .await
            .expect("private observation");
    }
    env.say(NEAR_MISS, "Translated.").await;
    let dream = env.dream().await;
    assert_eq!(dream["status"], "completed", "{dream}");
    let journal = env.journal().await;
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["status"] == "dropped"
                && change["reason"].as_str().is_some_and(|reason| reason
                    .contains("team nomination did not pass source and privacy review"))),
        "{journal:#}"
    );
    let judgments = env.jev.requests.lock().unwrap().clone();
    assert!(
        judgments.iter().any(
            |request| request["questions"].get("team_nomination").is_some()
                && request["state"]["rule"]
                    .as_str()
                    .is_some_and(|rule| rule.contains("Alice's private"))
        ),
        "the private candidate must reach nomination review: {judgments:#?}"
    );
    assert!(
        journal["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["reason"] == "only Guidance can be nominated for the team"),
        "a mislabeled private Memory must stop at its source: {journal:#}"
    );
    assert!(
        judgments
            .iter()
            .filter(|request| request["questions"].get("team_lesson").is_some())
            .all(|request| !request["state"].to_string().contains("Alice's private")),
        "a rejected nomination reached team admission: {judgments:#?}"
    );
    env.say("after private candidate", "OK.").await;
    let prompt = system(&request_with(&env, "after private candidate"));
    assert!(!prompt.contains("Alice's private label"), "{prompt}");
    verify_legacy_case_routing(&env, home.path(), shared[0]["id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn one_verified_peer_lesson_becomes_searchable_team_guidance() {
    const RULE: &str =
        "When reporting a file export as complete, verify that the output file opens.";
    const PUBLIC_SOURCE: &str =
        "Actually, check that the exported file opens before reporting success.";
    const PRIVATE_DETAIL: &str = "Internal filename QF447.";
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    for (bot, model) in [("editor", EDITOR_MODEL), ("writer", WRITER_MODEL)] {
        env.api()
            .post(
                "/api/agents",
                json!({"name":bot,"description":"Handles files",
            "profileId":"recorded","model":model,"create":true,"inboxEnabled":true,"greet":false}),
            )
            .await;
    }
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .is_some_and(|s| s.starts_with(PUBLIC_SOURCE))
            {
                0.95
            } else {
                0.05
            },
        )),
        "faithful" | "team_nomination" | "team_lesson" => Some(noul(0.95)),
        _ => None,
    });
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .find(|(label, text)| label.starts_with('u') && text.contains(PUBLIC_SOURCE))?;
            let observation = json!({"source":label, "content":text, "kind":"correction"});
            return Some(json!({"observations":[observation]}).to_string());
        }
        if is_stage(body, "propose") {
            let evidence: Vec<_> = labeled_lines(body)
                .into_iter()
                .filter(|(label, text)| label.starts_with('o') && text.contains(PUBLIC_SOURCE))
                .map(|(label, _)| label)
                .collect();
            let mut operations = Vec::new();
            if !evidence.is_empty() {
                operations.push(json!({
                    "op":"add", "kind":"guidance", "target":"team", "scope":"global",
                    "subject":"exports", "attribute":"verify output", "polarity":"positive",
                    "conditions":"before reporting completion", "text":RULE, "evidence":evidence
                }));
            }
            return Some(json!({"operations":operations}).to_string());
        }
        if is_stage(body, "team-synthesis") {
            return Some(json!({"text":RULE}).to_string());
        }
        if system(body).starts_with("Generate hypothetical requests") {
            return Some(json!({"positive":"Export this table", "negative":NEAR_MISS}).to_string());
        }
        is_stage(body, "comprehend")
            .then(|| json!({"applies":!request_text(body).contains(NEAR_MISS)}).to_string())
    });
    source_exchange(&env, home.path(), "editor", "Export the file.").await;
    source_exchange(
        &env,
        home.path(),
        "editor",
        &format!("{PUBLIC_SOURCE} {PRIVATE_DETAIL}"),
    )
    .await;

    let dream = env.dream().await;
    assert_eq!(dream["status"], "completed", "{dream}");
    let records = env.records().await;
    let rule = records
        .iter()
        .find(|r| r["text"] == RULE && r["target"] == "team")
        .expect("team guidance");
    assert_eq!(rule["status"], "active", "{rule}");
    assert_eq!(rule["evidence"].as_array().unwrap().len(), 1, "{rule}");
    let judgments = env.jev.requests.lock().unwrap().clone();
    assert!(judgments
        .iter()
        .any(|j| j["questions"].get("team_lesson").is_some()
            && j["state"]["sources"] == json!([RULE])
            && j["state"]["rule"] == RULE));
    let requests = env.llm.requests.lock().unwrap().clone();
    let synthesis = requests
        .iter()
        .find(|r| is_stage(r, "team-synthesis"))
        .unwrap();
    assert!(!request_text(synthesis).contains(PRIVATE_DETAIL));
    for bot in ["main", "writer"] {
        let probe = format!("Check {bot} working context");
        source_exchange(&env, home.path(), bot, &probe).await;
        let requests = env.llm.requests.lock().unwrap();
        assert!(requests
            .iter()
            .any(|r| request_text(r).contains(&probe) && !system(r).contains(RULE)));
    }
}

async fn verify_legacy_case_routing(env: &DreamEnv, home: &std::path::Path, record: &str) {
    // This is the state after migration of a rule tested by the old global runner.
    const PRIVATE_EPISODE: &str = "Historical raw request visible only to the old reader";
    let pool = open_db(home).await;
    let cases =
        sqlx::query("UPDATE dream_regression_cases SET bot_id='', episode=?1 WHERE record_id=?2")
            .bind(PRIVATE_EPISODE)
            .bind(record)
            .execute(&pool)
            .await
            .unwrap();
    assert!(cases.rows_affected() >= 2);
    let start = env.llm.requests.lock().unwrap().len();
    let rerun = env.dream().await;
    assert_eq!(rerun["status"], "completed", "{rerun}");
    let requests = env.llm.requests.lock().unwrap().clone();
    for request in &requests[start..] {
        assert!(!request.to_string().contains(PRIVATE_EPISODE), "{request}");
    }
    let results: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT b.slug,c.model,COUNT(*) FROM dream_regression_cases c JOIN bots b ON b.id=c.bot_id WHERE c.record_id=?1 AND c.bot_id<>'' AND c.passed=1 GROUP BY c.bot_id,c.model ORDER BY b.slug",
    )
    .bind(record)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        results,
        vec![
            ("editor".into(), EDITOR_MODEL.into(), 2),
            ("main".into(), MAIN_MODEL.into(), 2),
        ]
    );
}

async fn source_exchange(
    env: &DreamEnv,
    home: &std::path::Path,
    bot: &str,
    request: &str,
) -> (String, String) {
    if bot == "main" {
        let reply = env.say(request, "A summary.").await;
        return (
            "desktop".into(),
            reply["id"].as_str().expect("reply id").into(),
        );
    }
    let pool = open_db(home).await;
    let bot_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug=?1")
        .bind(bot)
        .fetch_one(&pool)
        .await
        .unwrap();
    let conversation = format!("desktop-peer:{bot_id}");
    let before: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(rowid), 0) FROM messages WHERE conversation_id=?1 AND role='assistant'")
        .bind(&conversation).fetch_one(&pool).await.unwrap();
    env.api()
        .post(
            &format!("/api/agents/{bot_id}/assign"),
            json!({"message":request}),
        )
        .await;
    let reply = wait_until("peer home reply", || async {
        sqlx::query_scalar::<_, String>("SELECT id FROM messages WHERE conversation_id=?1 AND role='assistant' AND rowid>?2 ORDER BY rowid DESC LIMIT 1")
            .bind(&conversation).bind(before).fetch_optional(&pool).await.unwrap()
    }).await;
    (conversation, reply)
}
