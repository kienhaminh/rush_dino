//! Pinned instructions (docs/features/memory.md): Main creates a pin from the user's words, a
//! newer pin on the same claim key supersedes the older, and the operator only reads them; the
//! Brain screen is read-only.
//!
//! Failure scenarios this E2E guards:
//! - an attribute alias ("tabs or spaces") is not resolved to its registry attribute, so two
//!   wordings of one claim get two keys and both stay active;
//! - a newer pin on the same key leaves the older active, or supersedes a pin of another
//!   claim;
//! - a pin on a new attribute is refused instead of registering the attribute;
//! - without Jev, two different instructions that share their first words get one
//!   attribute named from those words, so the second supersedes the first;
//! - blank text or text over the budget is accepted;
//! - the operator API still creates, edits or removes pins;
//! - an unsigned request lists pins.
//!
//! Writes `$CARGO_TARGET_TMPDIR/pinned_instructions.json`.
use std::sync::Arc;

use reqwest::{Method, StatusCode};
use rushdino_agent::pinned_instructions::{NewPin, PinnedInstructions};
use serde_json::{json, Value};

use crate::support::{
    mock_provider::{setup, Mock},
    server::write_artifact,
};

const PINS: &str = "/api/pinned-instructions";

fn active(list: &Value) -> Vec<(String, String)> {
    let mut pins: Vec<_> = list["pins"]
        .as_array()
        .expect("pins")
        .iter()
        .map(|pin| {
            (
                pin["text"].as_str().unwrap().to_owned(),
                pin["attribute"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    pins.sort();
    pins
}

fn pin(text: &str, attribute: &str) -> NewPin {
    NewPin {
        text: text.to_owned(),
        attribute: attribute.to_owned(),
        ..NewPin::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_creates_pins_newer_pins_supersede_and_the_operator_only_reads_them() {
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("ok".to_owned())).await;
    let store = PinnedInstructions::new(Arc::new(pool), 2000);
    let tabs = store
        .create(pin("Use tabs.", "Code Indentation"))
        .await
        .unwrap();
    assert_eq!(tabs.attribute, "code indentation");
    store
        .create(pin("Use spaces.", "tabs or spaces"))
        .await
        .unwrap();
    let fresh = store
        .create(pin("Sign every email Kien.", "Email Signature"))
        .await
        .unwrap();
    assert_eq!(fresh.attribute, "email signature");
    store.create(pin("Be brief.", "tone")).await.unwrap();

    let listed = api.get(PINS).await;
    assert_eq!(
        active(&listed),
        [
            ("Be brief.".to_owned(), "response tone".to_owned()),
            (
                "Sign every email Kien.".to_owned(),
                "email signature".to_owned()
            ),
            ("Use spaces.".to_owned(), "code indentation".to_owned()),
        ],
        "{listed}"
    );

    // Without Jev an attribute is named from the text; two instructions that only share
    // their first words get two keys, so neither supersedes the other.
    let logs = "From now on always put the audit logs in /logs.";
    let reports = "From now on always put the reports in /reports.";
    let mut fallback = Vec::new();
    for text in [logs, reports] {
        fallback.push(store.create(pin(text, "")).await.unwrap().attribute);
    }
    assert_ne!(fallback[0], fallback[1], "{fallback:?}");

    // Blank text and text over the budget are refused.
    for text in ["   ".to_owned(), "x".repeat(2001)] {
        assert!(store.create(pin(&text, "response length")).await.is_err());
    }

    // The operator API has no pin writes, and an unsigned request reads nothing.
    let id = &fresh.id;
    let writes = [
        (
            Method::POST,
            PINS.to_owned(),
            Some(json!({"text": "Pin this."})),
        ),
        (
            Method::PATCH,
            format!("{PINS}/{id}"),
            Some(json!({"text": "hijacked"})),
        ),
        (Method::DELETE, format!("{PINS}/{id}"), None),
    ];
    let mut refused = Vec::new();
    for (method, path, body) in writes {
        let (status, response) = api.call(method.clone(), &path, body).await;
        assert!(
            matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {path}: {status} {response}"
        );
        refused.push(json!({"method": method.as_str(), "status": status.as_u16()}));
    }
    let status = reqwest::Client::new()
        .get(format!("{}{PINS}", api.base))
        .send()
        .await
        .expect("unsigned request")
        .status();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let last = api.get(PINS).await;
    let texts: Vec<String> = active(&last).into_iter().map(|pin| pin.0).collect();
    assert!(
        texts.contains(&"Sign every email Kien.".to_owned())
            && texts.contains(&logs.to_owned())
            && texts.contains(&reports.to_owned()),
        "{last}"
    );

    write_artifact(
        "pinned_instructions.json",
        &json!({"listed": listed, "fallback": fallback, "refused": refused, "final": last}),
    );
}
