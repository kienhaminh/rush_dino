//! Guidance passes a comprehension test before the operator sees it (ADR 0035, #315): the
//! runtime model reads the assembled Epoch prompt with the item and predicts whether it applies
//! to an evidence episode the item was not written from and to a near-miss request where its
//! condition does not hold. Wording that fails is rephrased at most twice, then dropped.
//!
//! Failure scenarios this E2E guards:
//! - Guidance with one episode is proposed, or approved, before it can be tested;
//! - the test runs without the Epoch prompt, shows the item's own earlier wording beside it, or
//!   shows the outcome or the user's correction in the held-out episode;
//! - an item citing several episodes is meaning-checked or rephrased from the held-out one;
//! - an over-triggering item that applies to its near-miss is proposed, or a rephrase of an
//!   approved item that does so replaces it;
//! - an item that keeps failing is rephrased more than twice, or kept;
//! - a passing item's cases are not shown in the journal or kept for reruns;
//! - the test's model calls are not counted toward the dream's tokens.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_comprehension.json` and `dreaming_held_out.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, request_text, DreamEnv},
    server::write_artifact,
    text_of,
};

const RULE: &str = "When writing summaries, write them in English.";
const OVER: &str = "When writing, write in English.";
const OVER_AGAIN: &str = "When writing anything, write it in English.";
const NEAR_MISS: &str = "Translate the note into French";
/// Tokens the recorded provider reports per call.
const TOKENS_PER_CALL: u64 = 15;

/// Jev selects follow-ups starting with "Actually" and passes every meaning check.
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

/// The labels of `prefix` lines containing `needle`.
fn labels(body: &Value, prefix: char, needle: &str) -> Vec<String> {
    labeled_lines(body)
        .into_iter()
        .filter(|(label, text)| label.starts_with(prefix) && text.contains(needle))
        .map(|(label, _)| label)
        .collect()
}

/// The model extracts each correction and proposes with `propose`. It reads an item as
/// applying to the near-miss unless the item is about summaries, and rephrases `OVER` as
/// `rephrased` and anything else as `OVER_AGAIN`.
fn model(
    env: &DreamEnv,
    rephrased: &'static str,
    propose: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static,
) {
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations": propose(body)}).to_string());
        }
        let asked = text_of(&body["messages"][1]);
        if is_stage(body, "comprehend") {
            let applies = !asked.contains(NEAR_MISS) || !asked.contains("When writing summaries");
            return Some(json!({"applies": applies, "action": "answer"}).to_string());
        }
        is_stage(body, "rephrase").then(|| {
            let text = if asked.contains(&format!("\"{OVER}\"")) {
                rephrased
            } else {
                OVER_AGAIN
            };
            json!({"text": text}).to_string()
        })
    });
}

/// An `add` of Guidance about summary language reading `text`.
fn add(text: &str, evidence: Value, near_miss: Option<String>) -> Value {
    json!({"op": "add", "kind": "guidance", "subject": "user",
        "attribute": "summary language", "scope": "global", "polarity": "positive",
        "conditions": "when writing summaries", "target": "main", "text": text,
        "evidence": evidence, "near_miss": near_miss})
}

fn near_miss(body: &Value) -> Option<String> {
    labels(body, 'q', NEAR_MISS).into_iter().next()
}

/// The dream's model calls of `stage`, made after the first `from` requests.
fn calls(env: &DreamEnv, from: usize, stage: &str) -> Vec<Value> {
    env.llm.requests.lock().unwrap()[from..]
        .iter()
        .filter(|body| is_stage(body, stage))
        .cloned()
        .collect()
}

fn sent(env: &DreamEnv) -> usize {
    env.llm.requests.lock().unwrap().len()
}

/// The tokens of every dream model call after the first `from` requests.
fn dream_tokens(env: &DreamEnv, from: usize) -> u64 {
    let calls = env.llm.requests.lock().unwrap()[from..]
        .iter()
        .filter(|body| request_text(body).contains("[dreaming:"))
        .count();
    TOKENS_PER_CALL * calls as u64
}

fn changes(journal: &Value, operation: &str) -> Vec<Value> {
    journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["operation"] == operation)
        .cloned()
        .collect()
}

/// The item a comprehension call shows.
fn item_of(call: &Value) -> String {
    let asked = text_of(&call["messages"][1]);
    let (_, rest) = asked.split_once("reads: \"").expect("the item");
    rest.split_once('"').expect("its end").0.to_owned()
}

/// Upgrade must retain full legacy episodes, immutable Observations and other checkpoints.
/// Missing source questions must not be reconstructed from ambiguous, truncated excerpts.
#[tokio::test]
async fn legacy_question_episodes_survive_upgrade_without_guessing_from_excerpts() {
    use rushdino_common::db;

    let home = tempfile::tempdir().expect("home");
    let pool = db::init_pool(&home.path().join("data.db")).await.unwrap();
    let previous = tempfile::tempdir().unwrap();
    let migrations = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    for entry in std::fs::read_dir(migrations).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".sql") && name < "20261111160000" {
            std::fs::copy(&path, previous.path().join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(previous.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let question = format!(
        "Available request: Summarize in English. Preserve the literal Answer: in quotations. {} Do not translate the quoted phrases.",
        "Keep the original detail. ".repeat(30)
    );
    let evidence = json!({"agentId": "researcher", "derivedFrom": ["memory:source"]});
    let mut excerpts = Vec::new();
    for (id, request) in [
        (
            "first",
            "Available request: Summarize the meeting in English.",
        ),
        ("held-out", question.as_str()),
        ("orphan", "Unavailable request: Summarize in English."),
    ] {
        let excerpt: String = format!("researcher asked Main: {request} Answer: secret outcome")
            .chars()
            .take(500)
            .collect();
        sqlx::query("INSERT INTO observations (id,source_id,provenance,kind,signal,content,evidence_json,created_at) VALUES (?,?,'user','question_answer','asked_user',?,?,'2026-11-10T00:00:00Z')")
            .bind(id).bind(format!("question:{id}")).bind(&excerpt).bind(evidence.to_string())
            .execute(&pool).await.unwrap();
        excerpts.push(excerpt);
        if id != "orphan" {
            sqlx::query("INSERT INTO main_questions (id,agent_id,question,question_key,status,answer,provenance,created_at) VALUES (?,'researcher',?,?,'answered','secret outcome','user','2026-11-10T00:00:00Z')")
                .bind(id).bind(request).bind(id).execute(&pool).await.unwrap();
        }
    }
    for status in ["escalated", "unanswered"] {
        sqlx::query("INSERT INTO main_questions (id,agent_id,question,question_key,status,created_at) VALUES (?,'researcher','Not an Observation',?,?,'2026-11-10T00:00:00Z')")
            .bind(status).bind(status).bind(status).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT OR REPLACE INTO dream_checkpoints (scope,message_rowid,tool_rowid,observation_sequence,question_sequence,updated_at) VALUES ('global',0,0,0,99,'before'),('project',11,23,37,105,'before')")
        .execute(&pool).await.unwrap();
    pool.close().await;

    let env = DreamEnv::start(home.path(), |_| {}).await;
    let pool = db::init_pool(&home.path().join("data.db")).await.unwrap();
    let retained: Vec<(String, String, String, String, String, String, String)> = sqlx::query_as(
        "SELECT source_id,provenance,kind,signal,content,evidence_json,created_at FROM observations ORDER BY sequence",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        retained.len(),
        3,
        "raw log entries are not new Observations"
    );
    for (index, (source, provenance, kind, signal, content, encoded, created)) in
        retained.iter().enumerate()
    {
        assert_eq!(provenance, "user");
        assert_eq!(kind, "question_answer");
        assert_eq!(signal, "asked_user");
        assert_eq!(content, &excerpts[index]);
        assert_eq!(created, "2026-11-10T00:00:00Z");
        let mut kept: Value = serde_json::from_str(encoded).unwrap();
        let episode = kept.as_object_mut().unwrap().remove("legacyQuestion");
        if source == "question:held-out" {
            assert_eq!(episode, Some(json!(question)));
        } else if source == "question:orphan" {
            assert_eq!(episode, None);
        }
        assert_eq!(kept, evidence, "existing evidence stays intact");
    }
    let checkpoints: Vec<(String, i64, i64, i64, String)> = sqlx::query_as(
        "SELECT scope,message_rowid,tool_rowid,observation_sequence,updated_at FROM dream_checkpoints ORDER BY scope",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        checkpoints,
        vec![
            ("global".into(), 0, 0, 0, "before".into()),
            ("project".into(), 11, 23, 37, "before".into()),
        ]
    );
    for mutation in [
        "UPDATE observations SET content='changed'",
        "DELETE FROM observations",
    ] {
        assert!(
            sqlx::query(mutation).execute(&pool).await.is_err(),
            "{mutation}"
        );
    }
    pool.close().await;

    evaluate(&env);
    model(&env, RULE, |body| {
        let available = labels(body, 'o', "Available request");
        let mut orphaned = labels(body, 'o', "Unavailable request");
        orphaned.extend(available.first().cloned());
        let mut waiting = add(RULE, json!(orphaned), near_miss(body));
        waiting["attribute"] = json!("unrecoverable language");
        vec![add(RULE, json!(available), near_miss(body)), waiting]
    });
    env.say(NEAR_MISS, "Note traduite.").await;
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let journal = env.journal().await;
    let additions = changes(&journal, "add");
    assert_eq!(additions.len(), 2, "{journal:#}");
    assert_eq!(
        additions
            .iter()
            .filter(|change| change["status"] == "waiting")
            .count(),
        1,
        "{journal:#}"
    );
    let proposal = additions
        .iter()
        .find(|change| change["status"] == "proposed")
        .expect("recoverable proposal");
    assert_eq!(proposal["detail"]["comprehension"][0]["episode"], question);
    let tested = calls(&env, 0, "comprehend");
    assert_eq!(
        tested.len(),
        2,
        "only the recoverable episode and its near-miss"
    );
    let held_out = text_of(&tested[0]["messages"][1]);
    assert!(held_out.contains(&question), "{held_out}");
    assert!(
        !held_out.contains("secret outcome"),
        "outcome stays held out"
    );
    write_artifact(
        "dreaming_legacy_questions.json",
        &json!({"run": run, "journal": journal, "checkpoints": checkpoints, "comprehension": tested}),
    );
}

#[tokio::test]
async fn guidance_waits_for_a_second_episode_then_passes_its_comprehension_test() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    model(&env, RULE, |body| {
        let evidence = labels(body, 'o', "English");
        let shorter = labels(body, 'o', "keep it short");
        let record = labels(body, 'r', "active");
        let mut operations = Vec::new();
        if !evidence.is_empty() {
            // The first proposal names the near-miss; the attach relies on the stored one.
            let named = labels(body, 'r', "guidance").is_empty();
            operations.push(add(
                OVER,
                json!(evidence),
                near_miss(body).filter(|_| named),
            ));
        }
        if let (Some(record), false) = (record.first(), shorter.is_empty()) {
            operations.push(json!({"op": "rephrase", "record": record,
                "text": "When writing summaries, use English.", "evidence": shorter}));
            operations.push(
                json!({"op": "rephrase", "record": record, "text": OVER_AGAIN,
                "evidence": shorter, "near_miss": near_miss(body)}),
            );
            operations.push(json!({"op": "rephrase", "record": record, "text": OVER,
                "evidence": shorter, "near_miss": near_miss(body)}));
        }
        operations
    });

    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    let first = env.dream().await;
    assert_eq!(first["status"], "completed", "{first}");
    let requests = labels(&calls(&env, 0, "propose")[0], 'q', "");
    assert_eq!(requests.len(), 3, "the user's requests, not the replies");
    let journal = env.journal().await;
    let [waiting] = changes(&journal, "add").try_into().expect("one add");
    assert_eq!(waiting["status"], "waiting", "{journal:#}");
    assert_eq!(waiting["detail"]["nearMiss"], NEAR_MISS, "{waiting}");
    assert_eq!(env.records().await[0]["status"], "waiting");
    assert!(
        calls(&env, 0, "comprehend").is_empty(),
        "one episode cannot be held out"
    );
    let id = waiting["id"].as_str().expect("id");
    let (status, refused) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/dreams/journal/{id}/approve"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{refused}");

    // The held-out request runs a tool before its reply.
    let standup = json!({"tool": "bash", "args": {"command": "echo standup notes"}}).to_string();
    env.say(&standup, "Résumé du standup.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
    let main_system = text_of(
        &env.llm
            .requests
            .lock()
            .unwrap()
            .iter()
            .rfind(|body| !request_text(body).contains("[dreaming:"))
            .expect("a Main request")["messages"][0],
    );
    let from = sent(&env);
    let second = env.dream().await;
    assert_eq!(second["status"], "completed", "{second}");
    assert_eq!(
        second["tokens"].as_u64(),
        Some(dream_tokens(&env, from)),
        "{second}"
    );
    let tested = calls(&env, from, "comprehend");
    assert_eq!(
        tested.len(),
        4,
        "a held-out episode and a near-miss, before and after one rephrase"
    );
    assert_eq!(calls(&env, from, "rephrase").len(), 1);
    let epoch_start: String = main_system.chars().take(300).collect();
    for call in &tested {
        let system = text_of(&call["messages"][0]);
        assert!(
            system.starts_with(&epoch_start),
            "the Epoch prompt: {system}"
        );
        assert!(
            system.contains("## Learned guidance")
                && system.contains(&format!("- {}", item_of(call))),
            "the item in its section: {system}"
        );
    }
    for call in tested
        .iter()
        .filter(|call| !text_of(&call["messages"][1]).contains(NEAR_MISS))
    {
        let held_out = text_of(&call["messages"][1]);
        assert!(held_out.contains("echo standup notes"), "{held_out}");
        for hidden in ["Résumé du standup", "summaries in English please"] {
            assert!(
                !held_out.contains(hidden),
                "{hidden} is held out: {held_out}"
            );
        }
    }

    let journal = env.journal().await;
    let [proposal] = changes(&journal, "add").try_into().expect("one add");
    assert_eq!(proposal["status"], "proposed", "{journal:#}");
    // Guidance for Main waits for the operator, and the journal says why.
    assert_eq!(proposal["gate"], "approval", "{proposal}");
    assert!(proposal["gateReason"].is_string(), "{proposal}");
    assert_eq!(proposal["text"], RULE, "the rephrased wording");
    assert_eq!(proposal["detail"]["rephrased"], 1, "{proposal}");
    assert_eq!(proposal["detail"]["nearMiss"], NEAR_MISS, "{proposal}");
    let shown = proposal["detail"]["comprehension"]
        .as_array()
        .unwrap_or_else(|| panic!("cases: {proposal}"));
    assert_eq!(shown.len(), 2, "{proposal}");
    assert_eq!(
        (&shown[0]["applies"], &shown[1]["applies"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(shown[1]["episode"], NEAR_MISS);
    let record = proposal["recordId"].as_str().expect("record");
    let kept = env
        .api()
        .get(&format!("/api/dreams/records/{record}/cases"))
        .await;
    let kept = kept["cases"].as_array().expect("cases");
    assert_eq!(kept.len(), 2, "{kept:#?}");
    for (case, applies) in kept.iter().zip([true, false]) {
        assert_eq!(case["applies"], applies, "{case}");
        assert_eq!(case["model"], "gpt-6.1-terra", "{case}");
        assert_eq!(case["changeId"], proposal["id"], "{case}");
    }
    assert_eq!(kept[1]["episode"], NEAR_MISS);
    assert_eq!(env.records().await[0]["text"], RULE);
    env.approve(&proposal).await;
    let records = env.records().await;
    assert_eq!(records[0]["status"], "active", "{records:#?}");
    assert_eq!(records[0]["evidence"].as_array().map(Vec::len), Some(2));

    env.say("Actually, keep it short.", "OK.").await;
    let from = sent(&env);
    let third = env.dream().await;
    assert_eq!(third["status"], "completed", "{third}");
    let journal = env.journal().await;
    let rephrases = changes(&journal, "rephrase");
    assert_eq!(rephrases.len(), 3, "{journal:#}");
    let clarified = rephrases
        .iter()
        .find(|change| change["status"] == "proposed")
        .unwrap_or_else(|| panic!("the clarified rephrase: {rephrases:#?}"));
    assert_eq!(clarified["text"], RULE, "{clarified}");
    assert_eq!(clarified["detail"]["rephrased"], 1, "{clarified}");
    let kept_now = env
        .api()
        .get(&format!("/api/dreams/records/{record}/cases"))
        .await;
    assert!(
        kept_now["cases"]
            .as_array()
            .expect("cases")
            .iter()
            .any(|case| case["changeId"] == clarified["id"]),
        "{kept_now}"
    );
    for (text, reason) in [
        ("When writing summaries, use English.", "near-miss"),
        (OVER_AGAIN, "comprehension"),
    ] {
        assert!(
            rephrases.iter().any(|change| change["text"] == text
                && change["status"] == "dropped"
                && change["reason"]
                    .as_str()
                    .is_some_and(|why| why.contains(reason))),
            "{text} is dropped for {reason}: {rephrases:#?}"
        );
    }
    for call in calls(&env, from, "comprehend") {
        let asked = text_of(&call["messages"][1]);
        if !asked.contains(NEAR_MISS) {
            assert!(
                asked.contains("summaries in English please"),
                "the newest episode is held out: {asked}"
            );
        }
        if item_of(&call) == OVER_AGAIN {
            let system = text_of(&call["messages"][0]);
            assert!(
                !system.contains(&format!("- {RULE}")),
                "the item's own wording is not shown beside its rephrase: {system}"
            );
        }
    }
    let records = env.records().await;
    assert_eq!(
        (&records[0]["text"], &records[0]["version"]),
        (&json!(RULE), &json!(1)),
        "a failed rephrase leaves the item"
    );
    write_artifact(
        "dreaming_comprehension.json",
        &json!({"journal": journal, "records": records, "cases": kept}),
    );
}

/// One `add` per correction, each citing only its own, as a model reading a batch may do.
fn one_add_per_correction(body: &Value) -> Vec<Value> {
    labels(body, 'o', "English")
        .into_iter()
        .map(|label| add(OVER, json!([label]), near_miss(body)))
        .collect()
}

async fn two_corrections_and_a_near_miss(env: &DreamEnv) {
    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
}

#[tokio::test]
async fn an_over_triggering_item_fails_its_near_miss_and_is_dropped_after_two_rephrases() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    model(&env, OVER_AGAIN, one_add_per_correction);
    two_corrections_and_a_near_miss(&env).await;
    let from = sent(&env);
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    assert_eq!(
        dreamed["tokens"].as_u64(),
        Some(dream_tokens(&env, from)),
        "{dreamed}"
    );

    let near_misses = calls(&env, from, "comprehend")
        .into_iter()
        .filter(|call| text_of(&call["messages"][1]).contains(NEAR_MISS))
        .count();
    assert_eq!(near_misses, 3, "the first wording and two rephrases");
    assert_eq!(
        calls(&env, from, "rephrase").len(),
        2,
        "at most two rephrases"
    );
    let journal = env.journal().await;
    let [dropped] = changes(&journal, "add").try_into().expect("one add");
    assert_eq!(dropped["status"], "dropped", "{journal:#}");
    assert!(
        dropped["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("comprehension")),
        "{dropped}"
    );
    assert_eq!(changes(&journal, "attach").len(), 1, "{journal:#}");
    let records = env.records().await;
    assert_eq!(records.len(), 1, "{records:#?}");
    assert_eq!(records[0]["status"], "dropped", "no item is kept");
    assert_eq!(records[0]["text"], OVER);
}

#[tokio::test]
async fn an_item_citing_two_episodes_is_written_without_the_held_out_one() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    model(&env, RULE, |body| {
        let evidence = labels(body, 'o', "English");
        (evidence.len() == 2)
            .then(|| add(OVER, json!(evidence), near_miss(body)))
            .into_iter()
            .collect()
    });
    two_corrections_and_a_near_miss(&env).await;
    let from = sent(&env);
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let journal = env.journal().await;
    let [proposal] = changes(&journal, "add").try_into().expect("one add");
    assert_eq!(proposal["status"], "proposed", "{journal:#}");
    assert_eq!(proposal["text"], RULE, "{proposal}");
    let held_out = "summaries in English please";
    let episodes: Vec<String> = calls(&env, from, "comprehend")
        .iter()
        .map(|call| text_of(&call["messages"][1]))
        .filter(|asked| !asked.contains(NEAR_MISS))
        .collect();
    assert!(
        !episodes.is_empty()
            && episodes
                .iter()
                .all(|asked| asked.contains("Summarize the standup")),
        "the newest episode is the one tested: {episodes:#?}"
    );
    let checked: Vec<Value> = env
        .jev
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request["questions"].get("faithful").is_some())
        // Gather also checks each Observation against its own line; these check the item.
        .filter(|request| {
            request["state"]["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("When "))
        })
        .map(|request| request["state"]["sources"].clone())
        .collect();
    assert!(!checked.is_empty());
    for sources in &checked {
        assert!(
            !sources.to_string().contains(held_out),
            "the meaning check reads the other evidence only: {sources}"
        );
    }
    let [clarify] = calls(&env, from, "rephrase")
        .try_into()
        .expect("one rephrase");
    let asked = text_of(&clarify["messages"][1]);
    assert!(
        asked.contains("write summaries in English") && !asked.contains(held_out),
        "the rephrase sees the other evidence only: {asked}"
    );
    write_artifact(
        "dreaming_held_out.json",
        &json!({"journal": journal, "faithfulSources": checked}),
    );
}

#[tokio::test]
async fn merged_and_split_guidance_require_comprehension_for_every_output() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| config.dreaming.max_operations = 20).await;
    evaluate(&env);
    model(&env, RULE, |body| {
        let records = labels(body, 'r', "guidance");
        let stage = labels(body, 'o', "Actually, reorganize");
        if stage.is_empty() && records.is_empty() {
            let evidence = labels(body, 'o', "English");
            if evidence.len() < 2 {
                return vec![];
            }
            let mut first = add(RULE, json!(evidence), near_miss(body));
            first["attribute"] = json!("summary language");
            let mut second = first.clone();
            second["attribute"] = json!("summary style");
            second["issue"] = json!("summary style");
            second["text"] = json!("When writing summaries, use English.");
            return vec![first, second];
        }
        if stage.is_empty() || records.len() < 2 {
            return vec![];
        }
        vec![
            json!({"op":"merge", "records":records, "text":RULE}),
            json!({"op":"split", "record":records[0], "parts":[
                {"text":RULE, "near_miss":near_miss(body)},
                {"text":"When writing summaries, use English."}
            ]}),
        ]
    });
    env.say("Summarize the meeting", "Résumé.").await;
    env.say("Actually, write summaries in English.", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé.").await;
    env.say("Actually, summaries in English please.", "Sure.")
        .await;
    env.dream().await;
    let initial = env.journal().await;
    let adds = changes(&initial, "add");
    assert_eq!(
        adds.iter().filter(|c| c["status"] == "proposed").count(),
        2,
        "{initial:#}"
    );
    for add in &adds {
        env.approve(add).await;
    }
    env.say("Actually, reorganize the guidance.", "Sure.").await;
    let from = sent(&env);
    env.dream().await;
    let journal = env.journal().await;
    for op in ["merge", "split"] {
        let changes = changes(&journal, op);
        assert_eq!(changes.len(), 1, "{journal:#}");
        assert_eq!(changes[0]["status"], "dropped", "{journal:#}");
        assert!(changes[0]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("near-miss"));
    }
    assert_eq!(
        env.records()
            .await
            .iter()
            .filter(|r| r["status"] == "active")
            .count(),
        2
    );
    assert_eq!(
        calls(&env, from, "comprehend").len(),
        2,
        "only the split's first part can be tested"
    );
    model(&env, RULE, |body| {
        let records = labels(body, 'r', "active");
        if !labels(body, 'o', "Actually, merge").is_empty() && records.len() >= 2 {
            return vec![
                json!({"op":"merge", "records":records, "text":RULE, "near_miss":near_miss(body)}),
            ];
        }
        if !labels(body, 'o', "Actually, split").is_empty() && !records.is_empty() {
            return vec![json!({"op":"split", "record":records[0], "parts":[
                {"attribute":"summary language", "text":RULE, "near_miss":near_miss(body)},
                {"attribute":"summary style", "text":"When writing summaries, use English.", "near_miss":near_miss(body)}
            ]})];
        }
        vec![]
    });
    env.say("Actually, merge the guidance.", "Sure.").await;
    let from = sent(&env);
    env.dream().await;
    let journal = env.journal().await;
    let merge = changes(&journal, "merge")
        .into_iter()
        .find(|c| c["status"] == "proposed")
        .expect("tested merge");
    assert_eq!(calls(&env, from, "comprehend").len(), 2);
    let cases = env
        .api()
        .get(&format!(
            "/api/dreams/records/{}/cases",
            merge["recordId"].as_str().unwrap()
        ))
        .await;
    assert_eq!(cases["cases"].as_array().unwrap().len(), 2);
    env.approve(&merge).await;

    env.say("Actually, split the guidance.", "Sure.").await;
    let from = sent(&env);
    env.dream().await;
    let journal = env.journal().await;
    let split = changes(&journal, "split")
        .into_iter()
        .find(|c| c["status"] == "proposed")
        .expect("tested split");
    assert_eq!(calls(&env, from, "comprehend").len(), 4);
    for part in split["detail"]["parts"].as_array().unwrap() {
        let cases = env
            .api()
            .get(&format!(
                "/api/dreams/records/{}/cases",
                part.as_str().unwrap()
            ))
            .await;
        assert_eq!(cases["cases"].as_array().unwrap().len(), 2, "{cases}");
    }
    env.approve(&split).await;
    write_artifact("dreaming_comprehension_edits.json", &journal);
}
