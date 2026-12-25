//! Guidance measurement and retirement (ADR 0035, #317): each dream judges, with Jev, every
//! Main turn that retrieved an active item: whether the item's condition applied
//! (an opportunity), whether the reply took its action (compliance), and whether the user
//! corrected that reply (harm). Harm counts against an item only when it was the sole newly
//! admitted item that complied on the turn; otherwise the turn is flagged for review.
//!
//! Failure scenarios this E2E guards:
//! - an item with fewer opportunities than the minimum is retired or reverted;
//! - one correction shared by two complied items reverts either, or is not flagged;
//! - a new instruction, or a follow-up the model did not classify, after a complied reply
//!   counts as harm;
//! - an item harmed on two complied opportunities stays in prompts;
//! - the measured effect is missing from the records and the journal;
//! - a hand label is not compared with Jev's judgment;
//! - a reply nobody answered yet stops measuring later replies of other conversations;
//! - an item retired for failing the regression suite returns untested when its Issue recurs.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_measurement.json`.
use std::path::Path;

use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::write_artifact,
    text_of,
};

const ENGLISH: &str = "When writing summaries, write them in English.";
const TITLE: &str = "When writing summaries, start them with a title.";
const NEAR_MISS: &str = "Translate the note into French";
const RUNTIME_MODEL: &str = "gpt-6.2-sol";
const PREVIOUS_RUNTIME_MODEL: &str = "recorded";

/// Makes persisted regression cases look like measurements from the prior runtime model.
async fn mark_regressions_from_previous_model(home: &Path, record_id: &str) {
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open test database");
    let updated = sqlx::query("UPDATE dream_regression_cases SET model=? WHERE record_id=?")
        .bind(PREVIOUS_RUNTIME_MODEL)
        .bind(record_id)
        .execute(&pool)
        .await
        .expect("mark historical regression cases");
    assert!(updated.rows_affected() > 0, "regression cases were seeded");
    pool.close().await;
}

/// Jev selects follow-ups starting with "Actually", passes every meaning check and judges
/// Guidance use with `judge(item, request)`: (opportunity, complied).
fn evaluate(env: &DreamEnv, judge: impl Fn(&str, &str) -> (bool, bool) + Send + Sync + 'static) {
    env.jev.answer_with(move |name, _, state| {
        let chance = |yes: bool| Some(noul(if yes { 0.9 } else { 0.05 }));
        let item = state["item"].as_str().unwrap_or_default();
        let request = state["request"].as_str().unwrap_or_default();
        match name {
            "feedback" => chance(
                state["follow_up"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("Actually"),
            ),
            "faithful" => chance(true),
            "opportunity" => chance(judge(item, request).0),
            "complied" => chance(judge(item, request).1),
            _ => None,
        }
    });
}

fn labels(body: &Value, prefix: char, needle: &str) -> Vec<String> {
    labeled_lines(body)
        .into_iter()
        .filter(|(label, text)| label.starts_with(prefix) && text.contains(needle))
        .map(|(label, _)| label)
        .collect()
}

/// An `add` of Guidance about summaries for `issue`.
fn add(text: &str, attribute: &str, issue: &str, evidence: Vec<String>, body: &Value) -> Value {
    json!({"op": "add", "kind": "guidance", "subject": "user", "attribute": attribute,
        "issue": issue, "scope": "global", "polarity": "positive",
        "conditions": "when writing summaries", "target": "main", "text": text,
        "evidence": evidence, "near_miss": labels(body, 'q', NEAR_MISS).first()})
}

/// Each item's own Issue.
const OWN_ISSUES: [&str; 2] = [
    "summaries in the wrong language",
    "summaries without a title",
];

/// The model extracts one Observation per clause of a follow-up joined by " and ", reads an
/// item as applying to every episode but the near-miss, and proposes the English and title
/// item each correction names, for `issues`.
fn model(env: &DreamEnv, issues: [&'static str; 2]) {
    env.respond_with(summaries(issues));
}

/// The responder `model` installs.
fn summaries(issues: [&'static str; 2]) -> impl Fn(&Value) -> Option<String> + Send + Sync {
    move |body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            // A request for later turns is feedback, a remark about dates is left
            // unclassified, and anything else corrects the reply.
            let kind = if text.contains("going forward") {
                json!("feedback")
            } else if text.contains("dates") {
                Value::Null
            } else {
                json!("correction")
            };
            let observations: Vec<Value> = text
                .split(" and ")
                .map(|clause| json!({"source": label, "content": clause, "kind": kind}))
                .collect();
            return Some(json!({"observations": observations}).to_string());
        }
        if is_stage(body, "comprehend") {
            let applies = !text_of(&body["messages"][1]).contains(NEAR_MISS);
            return Some(json!({"applies": applies}).to_string());
        }
        if !is_stage(body, "propose") {
            return None;
        }
        let mut operations = Vec::new();
        for (needle, text, attribute, issue) in [
            ("English", ENGLISH, "summary language", issues[0]),
            ("title", TITLE, "summary title", issues[1]),
        ] {
            let evidence = labels(body, 'o', needle);
            if !evidence.is_empty() {
                operations.push(add(text, attribute, issue, evidence, body));
            }
        }
        Some(json!({"operations": operations}).to_string())
    }
}

/// Teaches the English and title items, which the Dreamer applies, and resets the session.
async fn two_applied_items(env: &DreamEnv) {
    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say(
        "Actually, write summaries in English and add a title",
        "Sure.",
    )
    .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say(
        "Actually, summaries in English please and with a title",
        "Sure.",
    )
    .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal().await;
    let proposals: Vec<Value> = journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["operation"] == "add" && change["status"] == "applied")
        .cloned()
        .collect();
    assert_eq!(proposals.len(), 2, "{journal:#}");
    env.api()
        .post("/api/conversations/desktop/reset", json!({}))
        .await;
    // Every subsequent work turn explicitly recalls the learned summaries, so its
    // outcome can be measured against a real memory tool result.
    *env.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        let last = messages.last()?;
        if last["role"] != "user" || body["tools"].as_array().is_none_or(Vec::is_empty) {
            return None;
        }
        Some(json!({"tool":"memory", "args":{"action":"search_memory", "query":"summaries"}}))
    }));
}

fn record<'r>(records: &'r [Value], text: &str) -> &'r Value {
    records
        .iter()
        .find(|record| record["text"] == text)
        .unwrap_or_else(|| panic!("no record {text}: {records:#?}"))
}

#[tokio::test]
async fn a_shared_correction_reverts_no_item_and_two_harms_revert_one() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.min_opportunities = 3;
    })
    .await;
    // Both items comply with the retro summary; only the English one applies elsewhere.
    evaluate(&env, |item, request| {
        let summary = request.starts_with("Summarize");
        let applies = summary && (item == ENGLISH || request.contains("retro"));
        (applies, applies)
    });
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;

    env.say("Summarize the retro", "Retro summary.").await;
    env.say("Actually, that was wrong.", "Sorry.").await;
    env.say("Summarize the demo", "Demo summary.").await;
    env.say("Actually, wrong again.", "Sorry.").await;
    env.say("Summarize the plan", "Plan summary.").await;
    env.say("Actually, still wrong.", "Sorry.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let records = env.records().await;
    let english = record(&records, ENGLISH);
    let title = record(&records, TITLE);
    assert_eq!(
        english["status"], "rejected",
        "harm on two turns reverts it"
    );
    assert_eq!(english["effect"]["harmed"], 2, "{english}");
    assert_eq!(english["effect"]["verdict"], "harmful", "{english}");
    assert_eq!(title["status"], "active", "{title}");
    assert_eq!(
        (
            &title["effect"]["opportunities"],
            &title["effect"]["harmed"]
        ),
        (&json!(1), &json!(0)),
        "the shared correction counts against neither: {title}"
    );
    assert_eq!(title["effect"]["flagged"], 1, "{title}");
    assert_eq!(title["effect"]["verdict"], "insufficient_data", "{title}");

    let journal = env.journal().await;
    let reverted = journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["operation"] == "add" && change["recordId"] == english["id"])
        .cloned()
        .expect("the English add");
    assert_eq!(reverted["status"], "undone", "{reverted}");
    assert_eq!(reverted["reason"], "wrong", "{reverted}");
    assert_eq!(
        journal["effects"][title["id"].as_str().unwrap()]["verdict"],
        "insufficient_data",
        "the journal shows the measured effect: {journal:#}"
    );

    // A hand label disagreeing with Jev on one turn shows in the calibration.
    let id = english["id"].as_str().unwrap();
    let measured = env.record_measurements(id).await;
    let demo = measured
        .iter()
        .find(|turn| turn["request"] == "Summarize the demo")
        .cloned()
        .unwrap_or_else(|| panic!("the demo turn: {measured:#?}"));
    assert_eq!(
        (&demo["complied"], &demo["harm"]),
        (&json!(true), &json!(true))
    );
    let turn = demo["id"].as_str().unwrap();
    env.label_measurement(turn, true, false).await;
    let calibration = env.calibration().await;
    assert_eq!(calibration["labeled"], 1, "{calibration}");
    assert_eq!(calibration["opportunityAgreement"], 1.0, "{calibration}");
    assert_eq!(calibration["complianceAgreement"], 0.0, "{calibration}");
    write_artifact(
        "dreaming_measurement.json",
        &json!({"records": records, "journal": journal, "measurements": measured,
                "calibration": calibration}),
    );
}

/// The scope's retires of record `id`, newest first.
fn retires_of(journal: &Value, id: &Value) -> Vec<Value> {
    journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["operation"] == "retire" && change["recordId"] == *id)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_low_compliance_item_retires_and_returns_when_its_issue_recurs() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.min_opportunities = 2;
        config.dreaming.low_compliance_percent = 50;
    })
    .await;
    // The English item applies to every summary request; the replies never comply.
    evaluate(&env, |item, request| {
        (item == ENGLISH && request.starts_with("Summarize"), false)
    });
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;

    env.say("Summarize the retro", "Résumé de la rétro.").await;
    env.say("Summarize the demo", "Résumé de la démo.").await;
    env.say("Thanks", "You're welcome.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let records = env.records().await;
    let english = record(&records, ENGLISH);
    assert_eq!(english["effect"]["verdict"], "low_compliance", "{english}");
    let journal = env.journal().await;
    let retires = retires_of(&journal, &english["id"]);
    assert_eq!(retires.len(), 1, "{journal:#}");
    let retire = &retires[0];
    assert_eq!(
        retire["status"], "applied",
        "a measured retire applies: {retire}"
    );
    assert!(
        retire["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("low compliance")),
        "{retire}"
    );
    assert!(
        retires_of(&journal, &record(&records, TITLE)["id"]).is_empty(),
        "an item without enough opportunities stays: {journal:#}"
    );
    let records = env.records().await;
    assert_eq!(record(&records, ENGLISH)["status"], "retired");

    // The wrong-language Issue recurs: the retired item returns instead of a new one.
    env.say("Summarize the plan", "Résumé du plan.").await;
    env.say("Actually, write summaries in English", "Sure.")
        .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let returned = env.journal().await;
    let returns: Vec<&Value> = returned["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["operation"] == "return" && change["recordId"] == english["id"])
        .collect();
    assert_eq!(returns.len(), 1, "{returned:#}");
    assert_eq!(returns[0]["status"], "applied", "{}", returns[0]);
    let after = env.records().await;
    assert_eq!(record(&after, ENGLISH)["status"], "active", "{after:#?}");
    assert_eq!(
        after.iter().filter(|r| r["text"] == ENGLISH).count(),
        1,
        "no second copy: {after:#?}"
    );
    write_artifact(
        "dreaming_measurement_low_compliance.json",
        &json!({"records": after, "journal": returned}),
    );
}

#[tokio::test]
async fn an_unanswered_reply_does_not_stop_measuring_other_conversations() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.min_opportunities = 2;
        // The item stays active, so the held reply is still measured after the first dream.
        config.dreaming.low_compliance_percent = 0;
    })
    .await;
    evaluate(&env, |item, request| {
        (item == ENGLISH && request.starts_with("Summarize"), false)
    });
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;

    // Desktop ends on a reply the user has not answered; the general session's turns come after it.
    env.say("Summarize the retro", "Résumé de la rétro.").await;
    let session = env
        .api()
        .post(
            "/api/conversations",
            json!({"source": "session", "title": "Phone"}),
        )
        .await;
    let session = session["id"].as_str().expect("conversation id").to_owned();
    env.say_in(&session, "Summarize the demo", "Résumé de la démo.")
        .await;
    env.say_in(&session, "Summarize the plan", "Résumé du plan.")
        .await;
    env.say_in(&session, "Thanks", "You're welcome.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let records = env.records().await;
    let english = record(&records, ENGLISH);
    assert_eq!(
        english["effect"]["opportunities"], 2,
        "both answered turns in the general session are measured: {english}"
    );
    assert_eq!(english["status"], "active", "{english}");

    // Once the user answers on desktop, its held reply is measured too, and only once.
    env.say("Thanks", "You're welcome.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let id = english["id"].as_str().unwrap();
    let measured = env.record_measurements(id).await;
    let mut requests: Vec<&str> = measured
        .iter()
        .filter_map(|turn| turn["request"].as_str())
        .filter(|request| request.starts_with("Summarize"))
        .collect();
    requests.sort_unstable();
    assert_eq!(
        requests,
        [
            "Summarize the demo",
            "Summarize the plan",
            "Summarize the retro"
        ],
        "{measured:#?}"
    );
    write_artifact(
        "dreaming_measurement_conversations.json",
        &json!({"records": records, "measurements": measured}),
    );
}

#[tokio::test]
async fn a_new_instruction_after_a_complied_reply_is_not_harm() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env, |item, request| {
        let applies = item == ENGLISH && request.starts_with("Summarize");
        (applies, applies)
    });
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;

    env.say("Summarize the retro", "Retro summary.").await;
    env.say("Actually, going forward avoid emoji.", "Will do.")
        .await;
    env.say("Summarize the demo", "Demo summary.").await;
    env.say("Actually, mind the dates.", "Will do.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let records = env.records().await;
    let english = record(&records, ENGLISH);
    let id = english["id"].as_str().unwrap();
    let measured = env.record_measurements(id).await;
    // Neither a new instruction nor a follow-up the model did not classify is a correction.
    for request in ["Summarize the retro", "Summarize the demo"] {
        let turn = measured
            .iter()
            .find(|turn| turn["request"] == request)
            .cloned()
            .unwrap_or_else(|| panic!("the {request} turn: {measured:#?}"));
        assert_eq!(
            (&turn["complied"], &turn["harm"], &turn["flagged"]),
            (&json!(true), &json!(false), &json!(false)),
            "{turn}"
        );
    }
    assert_eq!(english["effect"]["harmed"], 0, "{english}");
    write_artifact(
        "dreaming_measurement_instruction.json",
        &json!({"records": records, "measurements": measured}),
    );
}

#[tokio::test]
async fn guidance_over_its_budget_retires_the_weakest_item() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.guidance_budget_chars = 60;
    })
    .await;
    evaluate(&env, |_, _| (false, false));
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;

    env.say("Summarize the retro", "Retro summary.").await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let records = env.records().await;
    let journal = env.journal().await;
    let retires: Vec<Value> = [ENGLISH, TITLE]
        .iter()
        .flat_map(|text| retires_of(&journal, &record(&records, text)["id"]))
        .collect();
    assert_eq!(
        retires.len(),
        1,
        "one retire brings it within budget: {journal:#}"
    );
    assert!(
        retires[0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("budget of 60 characters")),
        "{}",
        retires[0]
    );
    assert_eq!(
        (&retires[0]["status"], &retires[0]["gate"]),
        (&json!("applied"), &json!("auto")),
        "a retire over budget applies: {}",
        retires[0]
    );
    write_artifact(
        "dreaming_measurement_budget.json",
        &json!({"records": records, "journal": journal}),
    );
}

#[tokio::test]
async fn one_new_item_per_issue() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env, |_, _| (false, false));
    model(&env, ["summary format", "summary format"]);
    env.say("Summarize the meeting", "Résumé de la réunion.")
        .await;
    env.say(
        "Actually, write summaries in English and add a title",
        "Sure.",
    )
    .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the standup", "Résumé du standup.").await;
    env.say(
        "Actually, summaries in English please and with a title",
        "Sure.",
    )
    .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let journal = env.journal().await;
    let adds: Vec<&Value> = journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["operation"] == "add")
        .collect();
    let applied: Vec<&&Value> = adds
        .iter()
        .filter(|change| change["status"] == "applied")
        .collect();
    assert_eq!(applied.len(), 1, "{journal:#}");
    assert!(
        adds.iter().any(|change| change["status"] == "dropped"
            && change["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("one new Guidance item per Issue"))),
        "the second item of the Issue waits for a later Epoch: {journal:#}"
    );
    write_artifact("dreaming_measurement_issue.json", &journal);
}

#[tokio::test]
async fn historical_regressions_rerun_under_the_fixed_runtime_model() {
    let home = tempfile::tempdir().expect("temp home");
    let mut env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env, |_, _| (false, false));
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;
    let records = env.records().await;
    let id = record(&records, ENGLISH)["id"].as_str().unwrap().to_owned();
    let tested = env.record_cases(&id).await;
    assert!(
        !tested.is_empty() && tested.iter().all(|case| case["model"] == RUNTIME_MODEL),
        "{tested:#?}"
    );
    mark_regressions_from_previous_model(home.path(), &id).await;
    env.restart(home.path()).await;
    // An unanswered check does not retire the rule or mark the new model as verified.
    env.respond_with(|body| is_stage(body, "comprehend").then(|| "{}".to_owned()));
    let unanswered = env.dream().await;
    assert_eq!(unanswered["status"], "completed", "{unanswered}");
    assert_eq!(record(&env.records().await, ENGLISH)["status"], "active");
    assert_eq!(env.record_cases(&id).await.len(), tested.len());
    model(&env, OWN_ISSUES);
    // The next binary's fixed Main model makes prior-model measurements stale.
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");

    let rerun = env.record_cases(&id).await;
    let next: Vec<&Value> = rerun
        .iter()
        .filter(|case| case["model"] == RUNTIME_MODEL)
        .collect();
    assert_eq!(next.len(), tested.len(), "every case reruns: {rerun:#?}");
    assert!(next.iter().all(|case| case["passed"] == true), "{rerun:#?}");
    let again = env.dream().await;
    assert_eq!(
        again["status"], "skipped",
        "the suite reruns once per model: {again}"
    );
    write_artifact(
        "dreaming_measurement_regression.json",
        &json!({"before": tested, "after": rerun}),
    );
}

#[tokio::test]
async fn an_item_that_failed_the_regression_suite_does_not_return_untested() {
    const REPHRASED: &str = "When writing summaries, use English.";
    let home = tempfile::tempdir().expect("temp home");
    let mut env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env, |_, _| (false, false));
    // An updated runtime can misread an older Guidance item; its rephrase reads correctly.
    env.respond_with(summaries(OWN_ISSUES));
    two_applied_items(&env).await;
    let records = env.records().await;
    let english_id = record(&records, ENGLISH)["id"].as_str().unwrap().to_owned();
    mark_regressions_from_previous_model(home.path(), &english_id).await;
    let base = summaries(OWN_ISSUES);
    env.respond_with(move |body| {
        let misread = body["model"] == RUNTIME_MODEL
            && is_stage(body, "comprehend")
            && text_of(&body["messages"][1]).contains(&format!("reads: \"{ENGLISH}\""));
        if misread {
            return Some(json!({"applies": false}).to_string());
        }
        if is_stage(body, "rephrase") {
            return Some(json!({"text": REPHRASED}).to_string());
        }
        base(body)
    });
    env.restart(home.path()).await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let rerun_cases = env.record_cases(&english_id).await;
    assert!(
        rerun_cases
            .iter()
            .any(|case| { case["model"] == RUNTIME_MODEL && case["passed"] == false }),
        "the failed case is saved under the current model: {rerun_cases:#?}"
    );
    let records = env.records().await;
    let english = record(&records, ENGLISH).clone();
    let journal = env.journal().await;
    let retires = retires_of(&journal, &english["id"]);
    assert_eq!(retires.len(), 1, "{journal:#}");
    assert_eq!(retires[0]["status"], "applied", "{journal:#}");

    // The wrong-language Issue recurs under the model that misread the item.
    env.say("Summarize the plan", "Résumé du plan.").await;
    env.say("Actually, write summaries in English", "Sure.")
        .await;
    env.say(NEAR_MISS, "Note traduite.").await;
    env.say("Summarize the review", "Résumé de la revue.").await;
    env.say("Actually, summaries in English please", "Sure.")
        .await;
    let dreamed = env.dream().await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let journal = env.journal().await;
    let changes = journal["changes"].as_array().expect("changes");
    assert!(
        !changes
            .iter()
            .any(|change| change["operation"] == "return" && change["recordId"] == english["id"]),
        "the misread wording is not proposed again: {journal:#}"
    );
    assert!(
        changes.iter().any(|change| change["operation"] == "add"
            && change["status"] == "applied"
            && change["text"] == REPHRASED),
        "a fresh add passes the comprehension test instead: {journal:#}"
    );
    write_artifact("dreaming_measurement_regression_return.json", &journal);
}

#[tokio::test]
async fn failed_measurement_retries_without_blocking_siblings_or_later_turns() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.min_opportunities = 100;
        config.dreaming.harm_to_revert = 100;
    })
    .await;
    evaluate(&env, |_, _| (true, true));
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;
    let fail = Arc::new(AtomicBool::new(true));
    let fail_jev = fail.clone();
    env.jev.answer_with(move |name, _, state| {
        if state["item"] == TITLE
            && state["request"] == "Summarize the retro"
            && fail_jev.load(Ordering::SeqCst)
        {
            return Some(json!({"type":"noul", "noul":"invalid"}));
        }
        match name {
            "feedback" => Some(noul(
                state["follow_up"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("Actually") as u8 as f64,
            )),
            "faithful" | "opportunity" | "complied" => Some(noul(0.9)),
            _ => None,
        }
    });
    env.say("Summarize the retro", "Retro summary.").await;
    env.say("Actually, that was wrong.", "Sorry.").await;
    env.say("Summarize the demo", "Demo summary.").await;
    env.say("Thanks.", "You're welcome.").await;
    assert_eq!(env.dream().await["status"], "completed");
    let records = env.records().await;
    let english = record(&records, ENGLISH)["id"].as_str().unwrap();
    let title = record(&records, TITLE)["id"].as_str().unwrap();
    let english_rows = env.record_measurements(english).await;
    let title_rows = env.record_measurements(title).await;
    assert!(english_rows
        .iter()
        .any(|m| m["request"] == "Summarize the retro"));
    assert!(!title_rows
        .iter()
        .any(|m| m["request"] == "Summarize the retro"));
    assert!(title_rows
        .iter()
        .any(|m| m["request"] == "Summarize the demo"));
    fail.store(false, Ordering::SeqCst);
    assert_eq!(env.dream().await["status"], "completed");
    let english_rows = env.record_measurements(english).await;
    let title_rows = env.record_measurements(title).await;
    for rows in [&english_rows, &title_rows] {
        let retro: Vec<_> = rows
            .iter()
            .filter(|m| m["request"] == "Summarize the retro")
            .collect();
        assert_eq!(retro.len(), 1, "{rows:#?}");
        assert_eq!(retro[0]["harm"], false);
        assert_eq!(retro[0]["flagged"], true);
    }
    let status = env.dream().await;
    assert!(
        status["status"] == "completed" || status["status"] == "skipped",
        "{status}"
    );
    assert_eq!(env.record_measurements(title).await.len(), title_rows.len());
}

#[tokio::test]
async fn pending_follow_up_keeps_only_its_reply_attribution_provisional() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| {
        config.dreaming.min_opportunities = 100;
        config.dreaming.harm_to_revert = 100;
    })
    .await;
    evaluate(&env, |_, _| (true, true));
    model(&env, OWN_ISSUES);
    two_applied_items(&env).await;
    let fail = Arc::new(AtomicBool::new(true));
    let fail_jev = fail.clone();
    env.jev.answer_with(move |name, _, state| {
        if name == "feedback"
            && state["follow_up"] == "Actually, that was wrong."
            && fail_jev.load(Ordering::SeqCst)
        {
            return Some(json!({"type":"noul", "noul":"invalid"}));
        }
        match name {
            "feedback" => Some(noul(
                state["follow_up"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("Actually") as u8 as f64,
            )),
            "faithful" | "opportunity" | "complied" => Some(noul(0.9)),
            _ => None,
        }
    });
    env.say("Summarize the retro", "Retro summary.").await;
    env.say("Actually, that was wrong.", "Sorry.").await;
    env.say("Summarize the demo", "Demo summary.").await;
    env.say("Thanks.", "You're welcome.").await;
    assert_eq!(env.dream().await["status"], "completed");
    let records = env.records().await;
    let english = record(&records, ENGLISH)["id"].as_str().unwrap();
    let title = record(&records, TITLE)["id"].as_str().unwrap();
    for id in [english, title] {
        let rows = env.record_measurements(id).await;
        let retro = rows
            .iter()
            .find(|m| m["request"] == "Summarize the retro")
            .unwrap();
        assert_eq!(retro["harm"], false);
        assert_eq!(retro["flagged"], false);
        assert!(rows.iter().any(|m| m["request"] == "Summarize the demo"));
    }
    let retro_judgments = || {
        env.jev
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| {
                request["state"]["request"] == "Summarize the retro"
                    && request["questions"]["opportunity"].is_object()
            })
            .count()
    };
    let judged = retro_judgments();
    assert_eq!(judged, 2);
    fail.store(false, Ordering::SeqCst);
    assert_eq!(env.dream().await["status"], "completed");
    for id in [english, title] {
        let rows = env.record_measurements(id).await;
        let retro: Vec<_> = rows
            .iter()
            .filter(|m| m["request"] == "Summarize the retro")
            .collect();
        assert_eq!(retro.len(), 1);
        assert_eq!(retro[0]["harm"], false);
        assert_eq!(retro[0]["flagged"], true);
    }
    assert_eq!(
        retro_judgments(),
        judged,
        "successful judgments must be reused"
    );
}
