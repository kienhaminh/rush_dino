mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
use serde_json::json;

#[tokio::test]
async fn routine_api_crud_manual_run_delivers_natural_reply_and_respects_quiet_if_empty() {
    let model = MockModel::new(vec![
        text_chunk("Morning check: 2 PRs need your review on main."),
        text_chunk("[NO_UPDATE]"),
        text_chunk("Reminder: your release build finished green."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // Create a recurring routine for `main`.
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/routines",
            Some(json!({
                "botId": "main",
                "name": "PR Check",
                "prompt": "Check open PRs and tell me if anything needs review.",
                "scheduleKind": "interval",
                "intervalSecs": 900,
                "quietIfEmpty": true
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let routine_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["botId"], "main");
    assert_eq!(created["enabled"], true);

    // List and patch the routine.
    let (status, list) = send_json(
        &app,
        signed_request(Method::GET, "/api/routines?botId=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);

    let (status, patched) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            &format!("/api/routines/{routine_id}"),
            Some(json!({ "name": "Morning PR Check" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["name"], "Morning PR Check");

    // Run #1: natural reply is delivered directly to `desktop` chat without robotic tags.
    let (status, run1) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/routines/{routine_id}/run"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run1["status"], "ok");
    let trace_id = run1["traceId"].as_str().unwrap();

    // Trace was recorded under kind="routine" and botId="main".
    let (status, trace) = send_json(
        &app,
        signed_request(Method::GET, &format!("/api/traces/{trace_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(trace["spans"][0]["kind"], "routine");
    assert_eq!(trace["spans"][0]["botId"], "main");

    // Desktop conversation received the exact natural assistant message.
    let msgs_after_run1 = state.store.load("desktop").await.unwrap().messages;
    assert_eq!(msgs_after_run1.len(), 1);
    assert_eq!(
        msgs_after_run1[0].content,
        "Morning check: 2 PRs need your review on main."
    );

    // Run #2: model replies [NO_UPDATE] with quietIfEmpty=true -> no new message in chat,
    // and prompt context included the previous summary so the bot knew what it already reported.
    let (status, run2) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/routines/{routine_id}/run"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run2["status"], "ok");
    let msgs_after_run2 = state.store.load("desktop").await.unwrap().messages;
    assert_eq!(msgs_after_run2.len(), 1);

    let recorded = model.recorded_requests();
    let run2_prompt = recorded[1]
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(run2_prompt.contains("2 PRs need your review"));

    // Run history endpoint lists both runs newest first.
    let (status, runs) = send_json(
        &app,
        signed_request(
            Method::GET,
            &format!("/api/routines/{routine_id}/runs?limit=10"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runs["items"].as_array().unwrap().len(), 2);

    // One-shot routine auto-disables after running.
    let (status, once) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/routines",
            Some(json!({
                "botId": "main",
                "name": "Build check",
                "prompt": "Tell me when build finishes.",
                "scheduleKind": "once",
                "afterSecs": 120
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let once_id = once["id"].as_str().unwrap().to_owned();
    let (status, _) = send_json(
        &app,
        signed_request(Method::POST, &format!("/api/routines/{once_id}/run"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, once_after) = send_json(
        &app,
        signed_request(Method::GET, &format!("/api/routines/{once_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(once_after["enabled"], false);

    // Delete routine and verify 404 on subsequent GET.
    let (status, _) = send_json(
        &app,
        signed_request(Method::DELETE, &format!("/api/routines/{routine_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send_json(
        &app,
        signed_request(Method::GET, &format!("/api/routines/{routine_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
