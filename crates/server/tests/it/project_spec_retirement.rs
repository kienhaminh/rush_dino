//! The operator retires a Spec whose area is gone and can reinstate it.
//! Production `build_app_with_state`, real migrations, HMAC, a recorded LLM at
//! the HTTP seam for the PM, the Plan nodes and the Verifier. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/project_spec_retirement/`.
//!
//! Failure modes this guards:
//! - a Spec is retired while a revision awaits approval, or an agent retires it;
//! - an open draft survives retirement and can still be submitted;
//! - a retired Spec stays pinned, accepts a draft, or a new Plan binds it;
//! - the retired file is missing or writable by an agent, or the live file lingers;
//! - a Plan admitted before retirement loses its Spec criteria;
//! - reinstating past the pinned token cap succeeds;
//! - reinstating does not restore the live file, the pin and Plan binding.
use crate::support::{
    spec_flow::{
        approve, create_plan, last_verifier_criteria, start, wait_terminal, Evidence, LOGIN,
    },
    tool_llm::ToolHarness,
};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

fn parse(result: &str) -> Value {
    serde_json::from_str(result).unwrap_or_else(|_| panic!("not JSON: {result}"))
}

async fn pinned_tokens(h: &ToolHarness, project: &str) -> i64 {
    h.api.get(&format!("/api/projects/{project}/pins")).await["estimatedTokens"]
        .as_i64()
        .expect("estimated tokens")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retired_specs_stop_binding_until_reinstated() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    let library = home.path().join("projects").join(&a).join("library");
    let live_file = library.join("specs/login.md");
    let retired_file = library.join("specs/retired/login.md");
    let draft_file = library.join("specs/login.draft.md");
    let retire = format!("/api/projects/{a}/specs/login/retire");
    let reinstate = format!("/api/projects/{a}/specs/login/reinstate");
    let bound = json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]);

    h.tool(&conv_a, "spec", json!({"action": "list"})).await;
    let glossary_only_tokens = pinned_tokens(&h, &a).await;
    approve(&h, &a, &conv_a, LOGIN).await;
    let admitted = create_plan(&h, &conv_a, bound.clone()).await;
    let pinned_before = pinned_tokens(&h, &a).await;
    assert!(pinned_before > 0);

    let by_agent = h
        .tool(
            &conv_a,
            "spec",
            json!({"action": "retire", "slug": "login"}),
        )
        .await;
    evidence.record("agent.retire", json!(by_agent));
    assert!(by_agent.contains("unknown action retire"), "{by_agent}");

    // A revision awaiting approval is decided before the Spec can retire.
    let changed = LOGIN.replace("30 minutes", "10 minutes");
    h.tool(
        &conv_a,
        "spec",
        json!({"action": "draft", "slug": "login", "content": changed}),
    )
    .await;
    let submitted = parse(
        &h.tool(
            &conv_a,
            "spec",
            json!({"action": "submit", "slug": "login"}),
        )
        .await,
    );
    let (status, refused) = h.api.call(Method::POST, &retire, None).await;
    evidence.record("retire.awaiting_approval", refused.clone());
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused.to_string().contains("awaiting approval"),
        "{refused}"
    );
    let revision = submitted["revision"]["id"].as_str().unwrap();
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{a}/specs/login/revisions/{revision}/decision"),
            Some(json!({"decision": "reject", "note": "Keep 30 minutes."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // An open draft is rejected with the Spec.
    let draft = parse(
        &h.tool(
            &conv_a,
            "spec",
            json!({"action": "draft", "slug": "login", "content": changed}),
        )
        .await,
    );
    assert!(draft_file.exists());
    let (status, retired) = h.api.call(Method::POST, &retire, None).await;
    evidence.record("retire", retired.clone());
    assert_eq!(status, StatusCode::OK, "{retired}");
    assert!(retired["retiredAt"].is_string(), "{retired}");
    assert!(retired["path"]
        .as_str()
        .unwrap()
        .ends_with("specs/retired/login.md"));
    let closed = retired["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == draft["revision"]["id"])
        .cloned()
        .unwrap_or_default();
    assert_eq!(closed["state"], "rejected", "{retired}");
    assert!(!draft_file.exists());
    assert!(!live_file.exists());
    assert_eq!(std::fs::read_to_string(&retired_file).unwrap(), LOGIN);

    let (status, again) = h.api.call(Method::POST, &retire, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    // Retired: read-only, unpinned, unbindable, closed to drafts.
    let write = h
        .tool(
            &conv_a,
            "write",
            json!({"path": retired_file.to_str().unwrap(), "content": "AC-1: never expire"}),
        )
        .await;
    let pinned_retired = pinned_tokens(&h, &a).await;
    let redraft = h
        .tool(
            &conv_a,
            "spec",
            json!({"action": "draft", "slug": "login", "content": changed}),
        )
        .await;
    let new_plan = h
        .tool(
            &conv_a,
            "plan",
            json!({"action": "create", "graph": crate::support::spec_flow::graph(bound.clone())}),
        )
        .await;
    let listed = h.api.get(&format!("/api/projects/{a}/specs")).await;
    evidence.record(
        "retired",
        json!({"write": write, "pinnedTokens": pinned_retired, "draft": redraft,
               "plan": new_plan, "list": listed}),
    );
    assert!(write.contains("read-only"), "{write}");
    assert_eq!(std::fs::read_to_string(&retired_file).unwrap(), LOGIN);
    assert_eq!(pinned_retired, glossary_only_tokens);
    assert!(pinned_retired < pinned_before);
    assert!(redraft.contains("is retired"), "{redraft}");
    assert!(new_plan.contains("is retired"), "{new_plan}");
    assert!(listed["items"][0]["retiredAt"].is_string(), "{listed}");

    // A Plan admitted before retirement keeps its revision and criteria.
    start(&h, &admitted).await;
    let finished = wait_terminal(&h, &admitted).await;
    let criteria = last_verifier_criteria(&h);
    evidence.record(
        "admitted_before",
        json!({"state": finished["state"], "criteria": criteria}),
    );
    assert_eq!(finished["state"], "completed", "{finished}");
    assert!(
        criteria.as_array().is_some_and(|c| c
            .iter()
            .any(|c| c == "Spec login r1: AC-1: sessions expire after 30 minutes of inactivity.")),
        "{criteria}"
    );

    // Reinstating is refused when the pinned criteria would pass the cap.
    let cap = h.api.get(&format!("/api/projects/{a}/pins")).await["capTokens"]
        .as_i64()
        .unwrap();
    let glossary = library.join("glossary.md");
    let original_glossary = std::fs::read_to_string(&glossary).unwrap();
    let mut length = 30_000usize;
    for _ in 0..2 {
        std::fs::write(&glossary, "g".repeat(length)).unwrap();
        let tokens = pinned_tokens(&h, &a).await;
        length = (length as i64 + (cap - 10 - tokens) * 4) as usize;
    }
    std::fs::write(&glossary, "g".repeat(length)).unwrap();
    let near_cap = pinned_tokens(&h, &a).await;
    assert!(near_cap <= cap && near_cap > cap - 20, "{near_cap}");
    let (status, over) = h.api.call(Method::POST, &reinstate, None).await;
    evidence.record(
        "reinstate.over_cap",
        json!({"pinnedTokens": near_cap, "response": over}),
    );
    assert_eq!(status, StatusCode::CONFLICT, "{over}");
    assert!(over.to_string().contains("token"), "{over}");
    assert!(!live_file.exists());

    std::fs::write(&glossary, original_glossary).unwrap();
    let (status, reinstated) = h.api.call(Method::POST, &reinstate, None).await;
    evidence.record("reinstate", reinstated.clone());
    assert_eq!(status, StatusCode::OK, "{reinstated}");
    assert!(reinstated["retiredAt"].is_null(), "{reinstated}");
    assert_eq!(std::fs::read_to_string(&live_file).unwrap(), LOGIN);
    assert!(!retired_file.exists());
    assert_eq!(pinned_tokens(&h, &a).await, pinned_before);
    let rebound = create_plan(&h, &conv_a, bound).await;
    evidence.record("reinstate.plan", json!(rebound));

    evidence.write(
        "project_spec_retirement",
        "project_spec_retirement::retired_specs_stop_binding_until_reinstated",
    );
}
