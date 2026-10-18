//! Pinned instructions over HTTP: the user lists, creates, edits and removes them, and a newer
//! pin on the same claim key supersedes the older (ADR 0035, #314).
//!
//! Failure scenarios this E2E guards:
//! - an attribute alias ("tabs or spaces") is not resolved to its registry attribute, so two
//!   wordings of one claim get two keys and both stay active;
//! - a newer pin on the same key leaves the older active, or supersedes a pin of another
//!   scope (a Project pin replacing a global one, or one Project's pin another's);
//! - a pin on a new attribute is refused instead of registering the attribute;
//! - without Jev, two different instructions that share their first words get one
//!   attribute named from those words, so the second supersedes the first;
//! - an edit or removal is not applied, or a superseded or removed pin can still be edited;
//! - an attribute edit onto an occupied key (named by an alias) leaves the pin there active,
//!   or displaces a pin of another scope;
//! - a text-only and an attribute-only edit sent together lose one of the two changes;
//! - an unsigned request lists, creates, edits or removes pins;
//! - blank text, text over the budget or an unknown Project is accepted.
//!
//! Writes `$CARGO_TARGET_TMPDIR/pinned_instructions.json`.
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{
    mock_provider::{setup, Mock},
    server::write_artifact,
};

const PINS: &str = "/api/pinned-instructions";

fn active(list: &Value) -> Vec<(String, Option<String>, String)> {
    let mut pins: Vec<_> = list["pins"]
        .as_array()
        .expect("pins")
        .iter()
        .map(|pin| {
            (
                pin["text"].as_str().unwrap().to_owned(),
                pin["projectId"].as_str().map(str::to_owned),
                pin["attribute"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    pins.sort();
    pins
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_user_manages_pins_and_newer_pins_supersede() {
    let home = tempfile::tempdir().expect("home");
    let (api, _pool) = setup(home.path(), Mock::new("ok".to_owned())).await;
    let atlas = api.post("/api/projects", json!({"name": "Atlas"})).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let borealis = api.post("/api/projects", json!({"name": "Borealis"})).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let tabs = api
        .post(
            PINS,
            json!({"text": "Use tabs.", "attribute": "Code Indentation"}),
        )
        .await;
    assert_eq!(tabs["attribute"], "code indentation", "{tabs}");
    assert_eq!(tabs["projectId"], Value::Null, "{tabs}");
    let atlas_tabs = api
        .post(
            PINS,
            json!({"text": "Atlas uses tabs.", "attribute": "indentation", "projectId": atlas}),
        )
        .await;
    let borealis_tabs = api
        .post(
            PINS,
            json!({"text": "Borealis uses tabs.", "attribute": "indent style", "projectId": borealis}),
        )
        .await;
    let spaces = api
        .post(
            PINS,
            json!({"text": "Use spaces.", "attribute": "tabs or spaces"}),
        )
        .await;
    let atlas_spaces = api
        .post(
            PINS,
            json!({"text": "Atlas uses spaces.", "attribute": "code indentation", "projectId": atlas}),
        )
        .await;
    let fresh = api
        .post(
            PINS,
            json!({"text": "Sign every email Kien.", "attribute": "Email Signature"}),
        )
        .await;
    assert_eq!(fresh["attribute"], "email signature", "{fresh}");

    let listed = api.get(PINS).await;
    assert_eq!(
        active(&listed),
        [
            (
                "Atlas uses spaces.".to_owned(),
                Some(atlas.clone()),
                "code indentation".to_owned()
            ),
            (
                "Borealis uses tabs.".to_owned(),
                Some(borealis.clone()),
                "code indentation".to_owned()
            ),
            (
                "Sign every email Kien.".to_owned(),
                None,
                "email signature".to_owned()
            ),
            (
                "Use spaces.".to_owned(),
                None,
                "code indentation".to_owned()
            ),
        ],
        "{listed}"
    );
    let atlas_only = api.get(&format!("{PINS}?projectId={atlas}")).await;
    assert_eq!(
        active(&atlas_only),
        [(
            "Atlas uses spaces.".to_owned(),
            Some(atlas.clone()),
            "code indentation".to_owned()
        )],
        "{atlas_only}"
    );
    let global_only = api.get(&format!("{PINS}?scope=global")).await;
    assert_eq!(active(&global_only).len(), 2, "{global_only}");

    // Edit and remove.
    let id = |pin: &Value| pin["id"].as_str().unwrap().to_owned();
    let edited = api
        .send(
            Method::PATCH,
            &format!("{PINS}/{}", id(&spaces)),
            json!({"text": "Use four spaces."}),
        )
        .await;
    assert_eq!(edited["text"], "Use four spaces.", "{edited}");
    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("{PINS}/{}", id(&borealis_tabs)),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let after = api.get(PINS).await;
    let texts: Vec<String> = active(&after).into_iter().map(|pin| pin.0).collect();
    assert_eq!(
        texts,
        [
            "Atlas uses spaces.",
            "Sign every email Kien.",
            "Use four spaces."
        ],
        "{after}"
    );

    // Superseded and removed pins are history: they cannot be edited or removed again.
    for gone in [&tabs, &atlas_tabs, &borealis_tabs] {
        let (status, body) = api
            .call(
                Method::PATCH,
                &format!("{PINS}/{}", id(gone)),
                Some(json!({"text": "again"})),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("{PINS}/{}", id(&borealis_tabs)),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Refusals.
    let refusals = [
        json!({"text": "   "}),
        json!({"text": "x".repeat(2001), "attribute": "response length"}),
        json!({"text": "Use tabs.", "projectId": "no-such-project"}),
    ];
    let mut refused = Vec::new();
    for body in refusals {
        let (status, response) = api.call(Method::POST, PINS, Some(body.clone())).await;
        assert!(status.is_client_error(), "{body}: {status} {response}");
        refused.push(json!({"status": status.as_u16(), "response": response}));
    }
    let (status, _) = api
        .call(
            Method::PATCH,
            &format!("{PINS}/{}", id(&atlas_spaces)),
            Some(json!({"text": ""})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Only the signed operator manages pins.
    let client = reqwest::Client::new();
    let unsigned = [
        client.get(format!("{}{PINS}", api.base)),
        client
            .post(format!("{}{PINS}", api.base))
            .json(&json!({"text": "Agents may not pin."})),
        client
            .patch(format!("{}{PINS}/{}", api.base, id(&fresh)))
            .json(&json!({"text": "hijacked"})),
        client.delete(format!("{}{PINS}/{}", api.base, id(&fresh))),
    ];
    for request in unsigned {
        let status = request.send().await.expect("unsigned request").status();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let unsigned_after = api.get(PINS).await;
    assert_eq!(active(&unsigned_after).len(), 3, "{unsigned_after}");

    // Moving a pin onto an occupied key, named by an alias, displaces the pin there and
    // nothing in another scope.
    let moved = api
        .send(
            Method::PATCH,
            &format!("{PINS}/{}", id(&fresh)),
            json!({"attribute": "Tabs or Spaces"}),
        )
        .await;
    assert_eq!(moved["attribute"], "code indentation", "{moved}");
    assert_eq!(moved["text"], "Sign every email Kien.", "{moved}");
    let last = api.get(PINS).await;
    assert_eq!(
        active(&last),
        [
            (
                "Atlas uses spaces.".to_owned(),
                Some(atlas.clone()),
                "code indentation".to_owned()
            ),
            (
                "Sign every email Kien.".to_owned(),
                None,
                "code indentation".to_owned()
            ),
        ],
        "{last}"
    );
    let (status, body) = api
        .call(
            Method::PATCH,
            &format!("{PINS}/{}", id(&spaces)),
            Some(json!({"text": "Use two spaces."})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the displaced pin: {body}");

    // Without Jev an attribute is named from the text; two instructions that only share
    // their first words get two keys, so neither supersedes the other.
    let logs = "From now on always put the audit logs in /logs.";
    let reports = "From now on always put the reports in /reports.";
    let named: Vec<Value> = [logs, reports]
        .into_iter()
        .map(|text| json!({"text": text}))
        .collect();
    let mut fallback = Vec::new();
    for body in named {
        fallback.push(api.post(PINS, body).await);
    }
    assert_ne!(
        fallback[0]["attribute"], fallback[1]["attribute"],
        "{fallback:?}"
    );
    let last = api.get(PINS).await;
    let texts: Vec<String> = active(&last).into_iter().map(|pin| pin.0).collect();
    assert!(
        texts.contains(&logs.to_owned()) && texts.contains(&reports.to_owned()),
        "{last}"
    );

    // A text-only and an attribute-only edit of one pin, sent together, both apply.
    let mut raced = Vec::new();
    for round in 0..20 {
        let racing = api
            .post(
                PINS,
                json!({"text": format!("Race {round}."), "attribute": format!("race {round}")}),
            )
            .await;
        let path = format!("{PINS}/{}", id(&racing));
        let text = format!("Race {round}, edited.");
        let attribute = format!("race {round} moved");
        let _ = tokio::join!(
            api.send(Method::PATCH, &path, json!({"text": text})),
            api.send(Method::PATCH, &path, json!({"attribute": attribute})),
        );
        let after_race = api.get(PINS).await;
        let pin = active(&after_race)
            .into_iter()
            .find(|pin| pin.0.starts_with(&format!("Race {round}")))
            .expect("the raced pin");
        assert_eq!((pin.0, pin.2), (text, attribute), "round {round}");
        raced.push(round);
    }

    write_artifact(
        "pinned_instructions.json",
        &json!({"listed": listed, "afterEdit": after, "refused": refused,
                "moved": moved, "fallback": fallback, "final": last,
                "racedRounds": raced.len()}),
    );
}
