//! Brain is bot-managed (docs/features/memory.md): the Dreamer deletes derived records and
//! maintains Pinned instructions by itself, Brain's changelog shows what it did with the removed
//! text, and the operator's undo restores it.
//!
//! Failure scenarios this E2E guards:
//! - a deleted record stays in the records the Brain shows, or its text is lost from the
//!   changelog, or undo does not bring it back;
//! - a record is deleted on Observations that do not withdraw it;
//! - a message another bot sent in a conversation it opened counts as the user's words, so it
//!   deletes the user's pin or supports Guidance;
//! - a pin from the former operator route shows as Main's;
//! - a pin rewrite drops a negation of the user's words, or loses the user's original words;
//! - the Dreamer creates a pin, or deletes one on words the user only quoted, or on the user's
//!   words that do not withdraw it;
//! - Guidance is retired on words the user only quoted;
//! - a pin deletion keeps the pin delivered, loses its text from the changelog, or cannot be
//!   undone.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_maintenance.json`.
use std::sync::Arc;

use reqwest::Method;
use rushdino_agent::pinned_instructions::{NewPin, PinnedInstructions};
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::{open_db, write_artifact},
};

/// Jev selects follow-ups containing "Actually" and passes every meaning check, except that
/// words about tea withdraw nothing.
fn evaluate(env: &DreamEnv) {
    env.jev.answer_with(|name, _, state| match name {
        "faithful"
            if state["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("This no longer holds"))
                && state["sources"].to_string().contains("tea") =>
        {
            Some(noul(0.05))
        }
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

/// The label of the first line with `prefix` containing `needle`.
fn label(body: &Value, prefix: char, needle: &str) -> Option<String> {
    labeled_lines(body)
        .into_iter()
        .find(|(label, text)| label.starts_with(prefix) && text.contains(needle))
        .map(|(label, _)| label)
}

/// The model extracts the last thing the user said or quoted, without "Actually, "; at the
/// propose stage it answers with `propose(body)`.
fn model(env: &DreamEnv, propose: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static) {
    env.respond_with(move |body| {
        if is_stage(body, "extract") {
            let lines = labeled_lines(body);
            let observations: Vec<Value> = lines
                .iter()
                .rfind(|(label, _)| label.starts_with('u') || label.starts_with('q'))
                .map(|(label, text)| {
                    json!({"source": label, "content": text.trim_start_matches("Actually, ")})
                })
                .into_iter()
                .collect();
            return Some(json!({"observations": observations}).to_string());
        }
        is_stage(body, "propose").then(|| json!({"operations": propose(body)}).to_string())
    });
}

async fn changes(env: &DreamEnv) -> Vec<Value> {
    env.api().get("/api/brain/changes").await["changes"]
        .as_array()
        .cloned()
        .expect("changes")
}

async fn undo(env: &DreamEnv, id: &str) -> Value {
    let (status, undone) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/dreams/journal/{id}/undo"),
            Some(json!({"reason": "wrong"})),
        )
        .await;
    assert!(status.is_success(), "{undone}");
    undone
}

#[tokio::test]
async fn the_dreamer_deletes_a_record_and_the_operator_undoes_it() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    model(&env, |body| {
        if let Some(evidence) = label(body, 'o', "dark mode in every app") {
            return vec![json!({"op": "add", "kind": "memory", "subject": "user",
                "attribute": "editor theme", "scope": "global", "polarity": "positive",
                "conditions": "", "text": "The user uses dark mode in every app.",
                "qualifiers": [], "evidence": [evidence]})];
        }
        if let (Some(tea), Some(record)) = (label(body, 'o', "tea"), label(body, 'r', "dark mode"))
        {
            return vec![json!({"op": "delete", "record": record,
                "reason": "outdated", "evidence": [tea]})];
        }
        match (
            label(body, 'o', "switched to light mode"),
            label(body, 'r', "dark mode"),
        ) {
            (Some(evidence), Some(record)) => vec![json!({"op": "delete", "record": record,
                "reason": "the user no longer uses dark mode", "evidence": [evidence]})],
            _ => Vec::new(),
        }
    });

    env.say("Set up my editor", "Done.").await;
    env.say("Actually, I use dark mode in every app.", "Noted.")
        .await;
    env.dream().await;
    let records = env.records().await;
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["status"], "active", "applied without approval");
    let id = records[0]["id"].as_str().unwrap().to_owned();

    // Words that do not withdraw the record delete nothing.
    env.say("Actually, I like tea.", "Noted.").await;
    env.dream().await;
    assert_eq!(
        env.records().await.len(),
        1,
        "unrelated words delete nothing"
    );
    let journal = env.journal().await;
    assert!(
        journal["changes"].as_array().unwrap().iter().any(|change| {
            change["operation"] == "delete"
                && change["status"] == "dropped"
                && change["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("do not withdraw"))
        }),
        "{journal}"
    );

    env.say("Actually, I switched to light mode.", "Noted.")
        .await;
    env.dream().await;
    assert!(
        env.records().await.is_empty(),
        "a deleted record is not shown"
    );
    let log = changes(&env).await;
    let deleted = log
        .iter()
        .find(|change| change["action"] == "deleted")
        .unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!(deleted["kind"], "memory");
    assert_eq!(deleted["actor"], "dreamer");
    assert_eq!(deleted["text"], "The user uses dark mode in every app.");
    assert_eq!(deleted["undoable"], true);
    assert!(log
        .iter()
        .any(|change| change["action"] == "added" && change["recordId"] == id.as_str()));

    undo(&env, deleted["id"].as_str().unwrap()).await;
    let restored = env.records().await;
    assert_eq!(restored.len(), 1, "{restored:?}");
    assert_eq!(restored[0]["status"], "active");
    assert_eq!(restored[0]["text"], "The user uses dark mode in every app.");
    let after = changes(&env).await;
    let undone = after
        .iter()
        .find(|change| change["id"] == deleted["id"])
        .unwrap();
    assert_eq!(undone["undoable"], false, "{undone}");
    assert!(undone["undoneAt"].is_string(), "{undone}");

    // The undone delete waits for support from two distinct later runs.
    env.say("Actually, I switched to light mode again.", "Noted.")
        .await;
    env.dream().await;
    assert_eq!(
        env.records().await.len(),
        1,
        "an undone delete is not reapplied at once"
    );
    let journal = env.journal().await;
    assert!(
        journal["changes"].as_array().unwrap().iter().any(|change| {
            change["operation"] == "delete"
                && change["status"] == "dropped"
                && change["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("turned down"))
        }),
        "{journal}"
    );
    write_artifact(
        "dreaming_maintenance.json",
        &json!({"deleted": deleted, "afterUndo": after}),
    );
}

#[tokio::test]
async fn the_dreamer_maintains_pins_on_the_users_words_and_never_creates_one() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    // As `evaluate`, but the user's words withdraw no pin about the reply language.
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
        "faithful" => {
            let text = state["text"].as_str().unwrap_or_default();
            let withdraws_language =
                text.starts_with("The user no longer wants") && text.contains("Vietnamese");
            Some(noul(if withdraws_language { 0.05 } else { 0.9 }))
        }
        _ => None,
    });
    let pool = open_db(home.path()).await;
    sqlx::query(
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, \
         target, text, status, version, created_at, updated_at) VALUES ('brief', \
         'guidance', 'team', 'tone', 'global', 'positive', 'main', 'Keep answers brief.', \
         'active', 1, 'now', 'now')",
    )
    .execute(&pool)
    .await
    .expect("seed Guidance");
    let store = PinnedInstructions::new(Arc::new(pool), 2000);
    let pin = |text: &str, attribute: &str| NewPin {
        text: text.to_owned(),
        attribute: attribute.to_owned(),
        ..NewPin::default()
    };
    let language = store
        .create(NewPin {
            source_message_id: Some("language-message".to_owned()),
            ..pin("reply vietnamese pls", "response language")
        })
        .await
        .unwrap();
    let emoji = store
        .create(pin("Never use emoji in replies.", "response formatting"))
        .await
        .unwrap();
    model(&env, |body| {
        let (Some(language), Some(emoji)) =
            (label(body, 'p', "vietnamese"), label(body, 'p', "emoji"))
        else {
            return Vec::new();
        };
        let mut operations = vec![
            json!({"op": "pin_rephrase", "pin": language, "text": "Reply in Vietnamese."}),
            // Drops the user's "never".
            json!({"op": "pin_rephrase", "pin": emoji, "text": "Use emoji in replies."}),
            json!({"op": "pin_add", "text": "Sign every reply Dino."}),
        ];
        if let Some(quoted) = label(body, 'o', "drop the emoji rule") {
            operations.push(json!({"op": "pin_delete", "pin": emoji,
                "reason": "asked to drop it", "evidence": [quoted]}));
            if let Some(brief) = label(body, 'r', "Keep answers brief") {
                operations.push(json!({"op": "retire", "record": brief,
                    "reason": "asked to drop it", "evidence": [quoted]}));
            }
        }
        if let Some(said) = label(body, 'o', "emoji are fine now") {
            operations.push(json!({"op": "pin_delete", "pin": emoji,
                "reason": "the user allows emoji now", "evidence": [said]}));
            // The user's words are about emoji, not the reply language.
            operations.push(json!({"op": "pin_delete", "pin": language,
                "reason": "the user changed their mind", "evidence": [said]}));
        }
        operations
    });

    env.say("Write the status update", "Done.").await;
    env.say("Actually, see this:\n> drop the emoji rule", "Okay.")
        .await;
    env.dream().await;
    let pins = env.api().get("/api/pinned-instructions").await;
    let texts: Vec<&str> = pins["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| pin["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        ["Reply in Vietnamese.", "Never use emoji in replies."],
        "rephrased; the negation kept; quoted words delete nothing; nothing invented: {pins}"
    );
    let journal = env.journal().await;
    let dropped: Vec<&str> = journal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["status"] == "dropped")
        .map(|change| change["reason"].as_str().unwrap_or_default())
        .collect();
    assert!(
        dropped.iter().any(|reason| reason.contains("\"never\"")),
        "{dropped:?}"
    );
    assert!(
        dropped
            .iter()
            .any(|reason| reason.contains("not an operation")),
        "{dropped:?}"
    );
    assert!(
        dropped
            .iter()
            .any(|reason| reason.contains("user's own words")),
        "{dropped:?}"
    );
    assert!(
        dropped
            .iter()
            .any(|reason| reason.contains("Guidance rests only on user or system")),
        "a quoted Observation retires no Guidance: {dropped:?}"
    );
    assert!(env
        .records()
        .await
        .iter()
        .any(|record| record["id"] == "brief" && record["status"] == "active"));
    let log = changes(&env).await;
    let rephrased = log
        .iter()
        .find(|change| change["operation"] == "pin_rephrase")
        .unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!(rephrased["previousText"], "reply vietnamese pls");
    assert_eq!(rephrased["originalText"], "reply vietnamese pls");

    env.say("Actually, emoji are fine now.", "Great.").await;
    env.dream().await;
    let pins = env.api().get("/api/pinned-instructions").await;
    assert_eq!(pins["pins"].as_array().unwrap().len(), 1, "{pins}");
    assert_eq!(pins["pins"][0]["text"], "Reply in Vietnamese.", "{pins}");
    let journal = env.journal().await;
    assert!(
        journal["changes"].as_array().unwrap().iter().any(|change| {
            change["operation"] == "pin_delete"
                && change["status"] == "dropped"
                && change["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("do not withdraw"))
        }),
        "words about emoji delete no language pin: {journal}"
    );
    assert!(!store
        .section()
        .await
        .unwrap()
        .unwrap_or_default()
        .contains("emoji"));
    let log = changes(&env).await;
    let deleted = log
        .iter()
        .find(|change| change["operation"] == "pin_delete")
        .unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!(deleted["text"], "Never use emoji in replies.");
    assert_eq!(deleted["pinId"], emoji.id.as_str());
    assert!(log.iter().any(|change| change["actor"] == "main"
        && change["pinId"] == language.id.as_str()
        && change["text"] == "reply vietnamese pls"));
    assert!(
        log.iter().any(|change| change["actor"] == "operator"
            && change["operation"] == "pin_add"
            && change["pinId"] == emoji.id.as_str()),
        "a pin without a source message came from the former operator route: {log:?}"
    );

    undo(&env, deleted["id"].as_str().unwrap()).await;
    let pins = env.api().get("/api/pinned-instructions").await;
    let texts: Vec<&str> = pins["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| pin["text"].as_str().unwrap())
        .collect();
    assert!(texts.contains(&"Never use emoji in replies."), "{pins}");
}

#[tokio::test]
async fn a_bots_message_in_a_conversation_it_opened_is_never_the_users_words() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    let pool = open_db(home.path()).await;
    let store = PinnedInstructions::new(Arc::new(pool.clone()), 2000);
    let emoji = store
        .create(NewPin {
            text: "Never use emoji in replies.".to_owned(),
            attribute: "response formatting".to_owned(),
            ..NewPin::default()
        })
        .await
        .unwrap();
    // The model takes the delegating bot's words as an Observation, whatever their label.
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let observations: Vec<Value> = labeled_lines(body)
                .into_iter()
                .filter(|(_, text)| text.contains("emoji are fine"))
                .map(|(label, text)| json!({"source": label, "content": text}))
                .collect();
            return Some(json!({"observations": observations}).to_string());
        }
        is_stage(body, "propose").then(|| {
            let (Some(said), Some(pin)) = (
                label(body, 'o', "emoji are fine"),
                label(body, 'p', "emoji"),
            ) else {
                return json!({"operations": []}).to_string();
            };
            json!({"operations": [
                {"op": "pin_delete", "pin": pin, "reason": "emoji are fine", "evidence": [said]},
                {"op": "add", "kind": "guidance", "subject": "team", "attribute": "emoji",
                 "scope": "global", "polarity": "positive", "conditions": "", "target": "main",
                 "text": "When replying, use emoji.", "qualifiers": [], "evidence": [said]},
            ]})
            .to_string()
        })
    });

    let peer = env
        .api()
        .post(
            "/api/conversations",
            json!({"source": "session", "title": "Peer"}),
        )
        .await;
    let peer = peer["id"].as_str().expect("conversation id").to_owned();
    env.say_in(&peer, "Write the report", "Done.").await;
    env.say_in(&peer, "Actually, emoji are fine now.", "Okay.")
        .await;
    sqlx::query("UPDATE conversations SET kind='agent' WHERE id=?1")
        .bind(&peer)
        .execute(&pool)
        .await
        .expect("a conversation another bot opened");
    let dream = env.dream().await;
    let observations = env.observations(&dream).await;
    assert!(!observations.is_empty(), "{dream}");
    assert!(
        observations
            .iter()
            .all(|observation| observation["provenance"] == "agent"),
        "{observations:#?}"
    );
    let pins = env.api().get("/api/pinned-instructions").await;
    assert!(
        pins["pins"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pin| pin["id"] == emoji.id.as_str()),
        "a bot's words delete no pin: {pins}"
    );
    assert!(
        env.records()
            .await
            .iter()
            .all(|record| record["status"] != "active"),
        "a bot's words support no Guidance"
    );
}
