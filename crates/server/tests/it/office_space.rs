//! The Office Space: pages through its routes, and asking Main about a page.

use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::support::{eventually, mock_provider};

#[tokio::test]
async fn office_pages_and_asking_main_about_one() {
    let home = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("Here is a friendlier intro.".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock.clone()).await;

    let (status, off) = api
        .call(Method::GET, "/api/spaces/office/pages", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{off}");

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:office" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["screens"][0]["route"], "/spaces/office");

    let (status, product) = api
        .call(
            Method::POST,
            "/api/spaces/office/pages",
            Some(json!({ "title": "Product", "section": "team" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{product}");
    let (status, notes) = api
        .call(
            Method::POST,
            "/api/spaces/office/pages",
            Some(json!({ "title": "Release notes", "parentId": product["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{notes}");
    let id = notes["id"].as_str().unwrap();

    let blocks = json!([
        { "id": "b1", "type": "heading", "text": "What's new" },
        { "id": "b2", "type": "todo", "text": "Dino review", "checked": true },
    ]);
    let (status, saved) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/office/pages/{id}"),
            Some(json!({ "blocks": blocks, "properties": { "status": "in_review" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["blocks"], blocks);
    let (status, bad) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/office/pages/{id}"),
            Some(json!({ "blocks": [{ "id": "x", "type": "html", "text": "<b>" }] })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

    let (status, asked) = api
        .call(
            Method::POST,
            &format!("/api/spaces/office/pages/{id}/messages"),
            Some(json!({ "message": "Make the intro friendlier." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    let conversation = asked["page"]["conversationId"].as_str().unwrap().to_owned();
    let run_id = asked["run"]["id"].as_str().unwrap();
    let finished = eventually(
        || async { api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");
    let expected =
        format!("[Office page: {id} | Title: Release notes]\n\nMake the intro friendlier.");
    assert!(
        mock.requests.lock().unwrap().iter().any(|body| {
            body["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|entry| {
                    entry["role"] == "user"
                        && entry["content"]
                            .as_str()
                            .is_some_and(|text| text.contains(&expected))
                })
            })
        }),
        "Main's request should name the page"
    );
    // The page keeps its conversation for the next question.
    let page = api.get(&format!("/api/spaces/office/pages/{id}")).await;
    assert_eq!(page["conversationId"], conversation);

    // Trash takes the children along; only a page in Trash is deleted for good.
    let pid = product["id"].as_str().unwrap();
    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("/api/spaces/office/pages/{pid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/office/pages/{pid}"),
            Some(json!({ "trashed": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    // A page in Trash has no Dino panel.
    let (status, _) = api
        .call(
            Method::POST,
            &format!("/api/spaces/office/pages/{pid}/messages"),
            Some(json!({ "message": "Still there?" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("/api/spaces/office/pages/{pid}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let list = api.get("/api/spaces/office/pages").await;
    assert_eq!(list["items"], json!([]));
}

#[tokio::test]
async fn a_bot_writes_its_own_pages_through_office_space_tool() {
    let home = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("ok".to_owned());
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let engine = state.engine().expect("engine");
    assert!(
        engine.tool_registry().get("office_space").is_none(),
        "office_space must stay unregistered while office is disabled"
    );
    assert!(engine.tool_registry().get("space").is_none());

    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:office" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let office_tool = engine
        .tool_registry()
        .get("office_space")
        .expect("office_space tool");
    let schema_props = office_tool.parameters()["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    assert!(
        !schema_props.contains_key("trashed"),
        "operator-only trashed must not appear in office_space schema: {schema_props:?}"
    );
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: "main".into(),
        ..Default::default()
    };

    let created_raw = rushdino_agent::runtime_context::with_tool_execution_context(
        ctx.clone(),
        office_tool.execute(json!({
            "action": "create_page",
            "title": "Weekly report",
            "markdown": "# Shipped\n\n- [x] Office"
        })),
    )
    .await
    .expect("create_page");
    let report: serde_json::Value = serde_json::from_str(&created_raw).unwrap();
    assert_eq!(report["createdBy"], "main");
    assert_eq!(report["section"], "team");
    assert_eq!(report["blocks"][1]["type"], "todo");
    let id = report["id"].as_str().unwrap();

    let updated_raw = rushdino_agent::runtime_context::with_tool_execution_context(
        ctx.clone(),
        office_tool.execute(json!({
            "action": "update_page",
            "id": id,
            "markdown": "Nothing new",
            "trashed": true
        })),
    )
    .await
    .expect("update_page");
    let rewritten: serde_json::Value = serde_json::from_str(&updated_raw).unwrap();
    assert_eq!(rewritten["blocks"][0]["text"], "Nothing new");
    assert_eq!(
        rewritten["trashed"], false,
        "bots cannot move pages to Trash via office_space"
    );

    // The operator's page stays the operator's.
    let (_, plan) = api
        .call(
            Method::POST,
            "/api/spaces/office/pages",
            Some(json!({ "title": "Plan" })),
        )
        .await;
    assert_eq!(plan["createdBy"], serde_json::Value::Null);
    let err = rushdino_agent::runtime_context::with_tool_execution_context(
        ctx,
        office_tool.execute(json!({
            "action": "update_page",
            "id": plan["id"].as_str().unwrap(),
            "title": "Mine now"
        })),
    )
    .await
    .expect_err("bot cannot edit operator page");
    assert!(!err.to_string().is_empty());

    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/office/toggle",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        engine.tool_registry().get("office_space").is_none(),
        "disabling office must remove office_space from ToolRegistry"
    );
}
