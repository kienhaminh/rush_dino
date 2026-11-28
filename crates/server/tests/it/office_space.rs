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
async fn a_bot_writes_its_own_pages_through_its_caller_token() {
    let home = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("ok".to_owned());
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:office" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let token = crate::support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            actor: "main".into(),
            ..Default::default()
        },
    );
    let bot = token.secret();

    let (status, report) = api
        .call_as(
            bot,
            Method::POST,
            "/api/spaces/office/pages",
            json!({ "title": "Weekly report", "markdown": "# Shipped\n\n- [x] Office" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["createdBy"], "main");
    assert_eq!(report["section"], "team");
    assert_eq!(report["blocks"][1]["type"], "todo");
    let id = report["id"].as_str().unwrap();

    let (status, rewritten) = api
        .call_as(
            bot,
            Method::PATCH,
            &format!("/api/spaces/office/pages/{id}"),
            json!({ "markdown": "Nothing new" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rewritten}");
    assert_eq!(rewritten["blocks"][0]["text"], "Nothing new");

    // The operator's page stays the operator's.
    let (_, plan) = api
        .call(
            Method::POST,
            "/api/spaces/office/pages",
            Some(json!({ "title": "Plan" })),
        )
        .await;
    assert_eq!(plan["createdBy"], serde_json::Value::Null);
    let (status, refused) = api
        .call_as(
            bot,
            Method::PATCH,
            &format!("/api/spaces/office/pages/{}", plan["id"].as_str().unwrap()),
            json!({ "title": "Mine now" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, _) = api
        .call_as(
            bot,
            Method::DELETE,
            &format!("/api/spaces/office/pages/{id}"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
