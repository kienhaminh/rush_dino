mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
use serde_json::json;

#[tokio::test]
async fn plugins_and_skills_routes_preserve_prompt_cache_prefix_with_append_only_deltas() {
    let model = MockModel::new(vec![
        text_chunk("turn 1"),
        text_chunk("turn 2"),
        text_chunk("turn 3"),
    ]);
    let (app, _state, _tmp) = test_app(Some(model.clone())).await;

    // 1) All built-in plugins start disabled; `design` exists under its 1-word ID.
    let (status, list) = send_json(&app, signed_request(Method::GET, "/api/plugins", None)).await;
    assert_eq!(status, StatusCode::OK);
    let items = list["items"].as_array().unwrap();
    let design = items
        .iter()
        .find(|p| p["id"] == "design")
        .expect("design plugin present");
    assert_eq!(design["source"], "builtin");
    assert_eq!(design["installed"], false);
    assert_eq!(design["enabled"], false);
    assert_eq!(design["builtIn"], true);

    // 2) Install `design` before Turn 1 -> its skills appear in Turn 1's frozen prefix.
    let (status, installed) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/plugins/install",
            Some(json!({ "id": "design" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(installed["installed"], true);
    assert_eq!(installed["enabled"], true);

    let (status, skills) = send_json(&app, signed_request(Method::GET, "/api/skills", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        skills["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "visual-design" && s["pluginId"] == "design")
    );

    // Turn 1: fixed core tools include both `skills` and `plugin` gateway; prefix has `visual-design`.
    let (status, _) = send_json(
        &app,
        signed_request(Method::POST, "/api/chat", Some(json!({ "message": "hi" }))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3) Mid-session: disable `design` and enable `video`.
    let (status, toggled) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/plugins/design",
            Some(json!({ "enabled": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(toggled["enabled"], false);

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/plugins/install",
            Some(json!({ "id": "video" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Turn 2: `tools[]` and prefix `[System, Available skills]` remain byte-for-byte IDENTICAL
    // (100% prompt cache hit!), while the plugin change is appended as a tail `[Runtime update]`.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "next" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Turn 3: no new changes -> delta from Turn 2 stays pinned in chronological position.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "third" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let reqs = model.recorded_requests();
    assert_eq!(reqs.len(), 3);

    // Top-level `tools[]` is 100% invariant across all 3 turns and exposes `plugin` + `skills`.
    let tool_names = |idx: usize| -> Vec<String> {
        reqs[idx]
            .tools
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|t| t.name.clone())
            .collect()
    };
    assert!(tool_names(0).iter().any(|n| n == "plugin"));
    assert!(tool_names(0).iter().any(|n| n == "skills"));
    assert_eq!(tool_names(0), tool_names(1));
    assert_eq!(tool_names(1), tool_names(2));

    // Prefix messages (System + frozen [Available skills]) are byte-for-byte identical across turns!
    assert_eq!(reqs[0].messages[0].content, reqs[1].messages[0].content);
    assert_eq!(reqs[0].messages[1].content, reqs[1].messages[1].content);
    assert!(reqs[0].messages[1].content.contains("[Available skills]"));
    assert!(reqs[0].messages[1].content.contains("visual-design"));

    // Turn 2 received the append-only [Runtime update] delta right before "next".
    let delta_idx = reqs[1]
        .messages
        .iter()
        .position(|m| m.content.contains("[Runtime update]"))
        .expect("Turn 2 should receive append-only runtime update delta");
    assert!(reqs[1].messages[delta_idx].content.contains("video"));
    assert!(reqs[1].messages[delta_idx].content.contains("design"));
    assert_eq!(reqs[1].messages[delta_idx + 1].content, "next");

    // Turn 3 keeps Turn 2's entire prefix (including Turn 2's delta at the exact same index!).
    for i in 0..reqs[1].messages.len() {
        assert_eq!(
            reqs[1].messages[i].content, reqs[2].messages[i].content,
            "Turn 3 must keep Turn 2 prefix stable at index {i}"
        );
    }

    // Desktop transcript stays clean (never leaks [Runtime update] messages into UI).
    let (_, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    assert!(updates["messages"].as_array().unwrap().iter().all(|m| {
        !m["message"]["content"]
            .as_str()
            .unwrap_or("")
            .contains("[Runtime update]")
    }));

    // 4) Create, fetch, and delete a user skill via /api/skills.
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/skills",
            Some(json!({
                "name": "daily-brief",
                "description": "Summarize daily priorities.",
                "instructions": "List top 3 tasks."
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["name"], "daily-brief");
    assert_eq!(created["isBuiltIn"], false);

    let (status, detail) = send_json(
        &app,
        signed_request(Method::GET, "/api/skills/daily-brief", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        detail["instructions"]
            .as_str()
            .unwrap()
            .contains("List top 3 tasks.")
    );

    let (status, deleted) = send_json(
        &app,
        signed_request(Method::DELETE, "/api/skills/daily-brief", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);

    // 5) Uninstall `design` succeeds cleanly.
    let (status, _) = send_json(
        &app,
        signed_request(Method::DELETE, "/api/plugins/design", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}
