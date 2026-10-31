//! Experiments and Variants over the HTTP API, with an offline Ollama profile:
//! - two Variants that differ only in skill subset get different snapshot
//!   digests, and creation reports the `skillIndex` token difference;
//! - re-creating a Variant with reordered, duplicated subsets returns its id;
//! - changing a skill the Variant includes gives the same spec a new id;
//! - an unused Variant can be edited (new id), a used one is refused with
//!   `variant_in_use`;
//! - blocked tools, unknown skills and unknown models are refused with stable codes;
//! - archived Experiments refuse new Variants.
//!
//! Writes the responses to `$CARGO_TARGET_TMPDIR/experiment_variants.json`.
//!
//! Failure modes this guards:
//! - the tool subset filters `toolDigest` but L1 still lists every tool;
//! - subsets are hashed in request order, so reordering makes a new Variant;
//! - the id covers only the spec, so a changed skill keeps a stale snapshot;
//! - the unknown-tool check fires before the blocked-tool check;
//! - models on catalog-less profiles are always rejected;
//! - editing a used Variant succeeds because only the new content is checked.
use crate::support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn send(app: &axum::Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let payload = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read body");
    (
        status,
        serde_json::from_slice(&payload).unwrap_or(Value::Null),
    )
}

fn skill(name: &str, description: &str) -> Value {
    json!({"name": name, "description": description, "instructions": format!("Steps for {name}.")})
}

#[tokio::test]
async fn variants_are_content_addressed_validated_and_frozen_once_used() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    config.profiles = vec![
        ProviderProfile {
            id: "offline-ollama".to_owned(),
            name: "Offline Ollama".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: Some("http://127.0.0.1:11434".to_owned()),
        },
        ProviderProfile {
            // OpenAI's own endpoint runs only the models its catalog lists.
            id: "openai-catalog".to_owned(),
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: None,
        },
    ];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline-ollama".to_owned(),
        model: "llama3.2".to_owned(),
    });
    let (app, state) =
        support::build_test_app_with_state(home.path(), config, CredentialsConfig::default()).await;
    let mut artifact = serde_json::Map::new();

    for body in [
        skill("alpha-notes", "Summarise meeting notes into action items."),
        skill(
            "beta-research",
            "Research a topic across several sources, compare the claims, and cite each one in a short structured report.",
        ),
    ] {
        let (status, _) = send(&app, Method::POST, "/api/skills", body).await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Skill subset", "description": "Does beta-research pay for itself?"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let exp_id = experiment["id"].as_str().expect("experiment id").to_owned();
    let variants = format!("/api/experiments/{exp_id}/variants");

    let (status, a) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "A", "spec": {"skills": ["alpha-notes"]}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{a}");
    let (status, b) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "B", "spec": {"skills": ["alpha-notes", "beta-research"]}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{b}");
    let a_id = a["variant"]["id"].as_str().expect("a id").to_owned();
    let b_id = b["variant"]["id"].as_str().expect("b id").to_owned();

    assert_eq!(a["variant"]["spec"]["model"]["profileId"], "offline-ollama");
    assert_eq!(a["variant"]["spec"]["model"]["model"], "llama3.2");
    assert_eq!(a["variant"]["spec"]["tools"], b["variant"]["spec"]["tools"]);
    assert_eq!(a["variant"]["toolDigest"], b["variant"]["toolDigest"]);
    assert_ne!(a_id, b_id);
    assert_ne!(
        a["variant"]["snapshotDigest"],
        b["variant"]["snapshotDigest"]
    );
    let skill_index = |v: &Value| v["variant"]["tokens"]["skillIndex"].as_i64().unwrap();
    assert!(skill_index(&b) > skill_index(&a));
    let b_vs_a = b["deltas"]
        .as_array()
        .expect("deltas")
        .iter()
        .find(|d| d["variantId"] == a_id.as_str())
        .expect("B reports its delta against A");
    assert_eq!(
        b_vs_a["tokens"]["skillIndex"].as_i64().unwrap(),
        skill_index(&b) - skill_index(&a)
    );
    assert_eq!(b_vs_a["tokens"]["toolDefinitions"], 0);
    assert!(b["deltaFromDefault"]["skillIndex"].is_i64());
    artifact.insert("variantA".into(), a.clone());
    artifact.insert("variantB".into(), b.clone());

    let tools: Vec<Value> = a["variant"]["spec"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .rev()
        .cloned()
        .collect();
    assert!(!tools.is_empty());
    assert!(!tools
        .iter()
        .any(|t| t == "request_user_input" || t == "image"));
    let (status, again) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "A again", "spec": {
            "profileId": "offline-ollama",
            "skills": ["alpha-notes", "alpha-notes"],
            "tools": tools,
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["variant"]["id"], a_id.as_str());
    assert_eq!(again["variant"]["name"], "A");
    assert_eq!(again["created"], false);
    artifact.insert("recreatedA".into(), again);

    let few_tools: Vec<Value> = tools.iter().take(2).cloned().collect();
    let (status, narrow) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "A narrow", "spec": {"skills": ["alpha-notes"], "tools": few_tools}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{narrow}");
    assert_ne!(narrow["variant"]["toolDigest"], a["variant"]["toolDigest"]);
    assert!(
        narrow["variant"]["tokens"]["l1Static"].as_i64()
            < a["variant"]["tokens"]["l1Static"].as_i64(),
        "the L1 tool list follows the tool subset"
    );

    for (spec, code) in [
        (
            json!({"tools": [few_tools[0], "request_user_input"]}),
            "variant_tool_blocked",
        ),
        (json!({"tools": ["image"]}), "variant_tool_blocked"),
        (json!({"tools": ["skill_search"]}), "variant_tool_blocked"),
        (json!({"tools": ["skill_load"]}), "variant_tool_blocked"),
        (
            json!({"tools": ["request_user_input"]}),
            "variant_tool_blocked",
        ),
        (
            json!({"skills": ["no-such-skill"]}),
            "variant_unknown_reference",
        ),
        (
            json!({"tools": ["no_such_tool"]}),
            "variant_unknown_reference",
        ),
        (
            json!({"agents": ["no-such-agent"]}),
            "variant_unknown_reference",
        ),
        (
            json!({"profileId": "openai-catalog", "model": "no-such-model"}),
            "variant_unknown_reference",
        ),
        (
            json!({"profileId": "no-such-profile"}),
            "variant_unknown_reference",
        ),
    ] {
        let (status, error) = send(
            &app,
            Method::POST,
            &variants,
            json!({"name": "bad", "spec": spec}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{spec}: {error}");
        assert_eq!(error["code"], code, "{spec}: {error}");
        artifact.insert(format!("refused {spec}"), error);
    }

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/skills",
        skill(
            "alpha-notes",
            "Summarise meeting notes into owners and deadlines.",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, a_changed) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "A after skill edit", "spec": {"skills": ["alpha-notes"]}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{a_changed}");
    assert_ne!(a_changed["variant"]["id"], a_id.as_str());
    assert_ne!(
        a_changed["variant"]["snapshotDigest"],
        a["variant"]["snapshotDigest"]
    );

    let (status, edited) = send(
        &app,
        Method::PUT,
        &format!("{variants}/{a_id}"),
        json!({"spec": {"skills": []}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let edited_id = edited["variant"]["id"]
        .as_str()
        .expect("edited id")
        .to_owned();
    assert_ne!(edited_id, a_id);
    assert_eq!(edited["variant"]["name"], "A");
    assert_eq!(edited["variant"]["tokens"]["skillIndex"], 0);
    let (status, _) = send(&app, Method::PUT, &format!("{variants}/{a_id}"), json!({})).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the edited Variant left the Experiment"
    );

    state
        .engine()
        .expect("engine")
        .mark_variant_used(&edited_id)
        .await
        .expect("mark used");
    let (status, frozen) = send(
        &app,
        Method::PUT,
        &format!("{variants}/{edited_id}"),
        json!({"spec": {"skills": ["beta-research"]}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{frozen}");
    assert_eq!(frozen["code"], "variant_in_use");
    artifact.insert("editUsed".into(), frozen);

    let (status, archived) = send(
        &app,
        Method::POST,
        &format!("{variants}/{b_id}/archive"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(archived["archivedAt"].is_string());

    let (status, view) = send(
        &app,
        Method::GET,
        &format!("/api/experiments/{exp_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let listed: Vec<&str> = view["variants"]
        .as_array()
        .expect("variants")
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert!(listed.contains(&edited_id.as_str()) && !listed.contains(&a_id.as_str()));
    assert!(view["variants"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == edited_id.as_str() && v["usedAt"].is_string()));
    artifact.insert("experiment".into(), view);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp_id}/archive"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, closed) = send(
        &app,
        Method::POST,
        &variants,
        json!({"name": "late", "spec": {}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(closed["code"], "experiment_archived");
    let (status, list) = send(&app, Method::GET, "/api/experiments", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list["items"][0]["archivedAt"].is_string());

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("experiment_variants.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&Value::Object(artifact)).expect("artifact json"),
    )
    .expect("write artifact");
}
