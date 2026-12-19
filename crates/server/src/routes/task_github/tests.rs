use super::*;

const URL: &str = "https://github.com/acme-labs/my_repo.rs/pull/42";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn no_redirects() -> Client {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap()
}

#[test]
fn only_exact_evidence_can_select_a_github_endpoint() {
    assert_eq!(
        linked_pull(URL, &[URL.into()]).unwrap().rest_path(),
        "/repos/acme-labs/my_repo.rs/pulls/42"
    );
    assert!(linked_pull(URL, &[format!("{URL}0")]).is_err());
    for url in [
        "http://github.com/a/b/pull/42",
        "https://github.com@evil.test/a/b/pull/42",
        "https://github.com/a/../pull/42",
        "https://github.com/a/%2f/pull/42",
        "https://github.com/a/b/pull/42/merge",
        "https://github.com/a/b/pull/42?x=1",
        "https://github.com/a/b/pull/0",
        "https://github.com/a/b/pull/+1",
        "https://github.com/a/b/pull/1#foo",
    ] {
        assert!(linked_pull(url, &[url.into()]).is_err(), "{url}");
    }
}

#[test]
fn quotes_in_history_are_cut_short() {
    assert_eq!(with_quote("Done.".into(), Some("  ")), "Done.");
    assert_eq!(
        with_quote("Done.".into(), Some(" Fix it ")),
        "Done.\n\nFix it"
    );
    let long = with_quote("Done.".into(), Some(&"x".repeat(QUOTE_MAX_CHARS + 5)));
    assert!(long.ends_with('…'));
    assert!(long.chars().count() < QUOTE_MAX_CHARS + 10);
}

#[test]
fn only_a_clean_reviewed_head_can_build_a_merge_put() {
    let github = GitHub {
        client: Client::new(),
        api: format!(
            "https://api.github.com{}",
            linked_pull(URL, &[URL.into()]).unwrap().rest_path()
        ),
        token: "fixture".into(),
    };
    let mut pr = json!({
        "html_url": URL, "number": 42, "state": "open", "title": "Fix",
        "base":{"ref":"main", "sha": SHA}, "head":{"ref":"feature", "sha": SHA},
        "merged":false, "draft":false, "mergeable":true, "mergeable_state":"clean"
    });
    let review: MergeRequest =
        serde_json::from_value(json!({"url": URL, "sha": SHA, "base":"main", "method":"squash"}))
            .unwrap();
    let build = |data: &Value| {
        github.merge_request(&serde_json::from_value(data.clone()).unwrap(), &review)
    };
    let req = build(&pr).unwrap().build().unwrap();
    assert_eq!(
        req.url().as_str(),
        "https://api.github.com/repos/acme-labs/my_repo.rs/pulls/42/merge"
    );
    assert_eq!(req.headers()["authorization"], "Bearer fixture");
    for (key, value) in [
        ("draft", json!(true)),
        ("merged", json!(true)),
        ("state", json!("closed")),
        ("mergeable", Value::Null),
        ("mergeable", json!(false)),
        ("mergeable_state", json!("blocked")),
        ("mergeable_state", json!("unknown")),
    ] {
        let mut changed = pr.clone();
        changed[key] = value;
        assert!(build(&changed).is_err(), "{key}");
    }
    pr["base"]["ref"] = json!("release");
    assert!(build(&pr).is_err());
    pr["base"]["ref"] = json!("main");
    pr["head"]["sha"] = json!("a".repeat(40));
    assert!(build(&pr).is_err());
}

#[tokio::test]
async fn github_redirects_and_conflicts_fail_without_forwarding_upstream_details() {
    use axum::{http::header, routing::get, Router};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/redirect",
            get(|| async {
                (
                    axum::http::StatusCode::FOUND,
                    [(header::LOCATION, "/target")],
                )
            }),
        )
        .route(
            "/target",
            get(|| async { Json(json!({"unexpected": true})) }),
        )
        .route(
            "/conflict",
            get(|| async { (axum::http::StatusCode::CONFLICT, "private details") }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = no_redirects();
    let redirect = send::<Value>(client.get(format!("http://{addr}/redirect"))).await;
    assert!(matches!(redirect, Err(AppError::Provider(_))));
    let conflict = send::<Value>(client.get(format!("http://{addr}/conflict")))
        .await
        .unwrap_err();
    assert!(matches!(conflict, AppError::Conflict(_)));
    assert!(!conflict.to_string().contains("private details"));
    server.abort();
}

#[tokio::test]
async fn reviewed_pr_merges_through_mock_github() {
    use axum::{
        routing::{get, put},
        Router,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let github = GitHub {
        client: no_redirects(),
        api: format!("http://{}/pulls/42", listener.local_addr().unwrap()),
        token: "fixture".into(),
    };
    let app = Router::new()
        .route(
            "/pulls/42",
            get(|| async {
                Json(json!({
                    "html_url":URL,"title":"Fix","number":42,"state":"open",
                    "head":{"ref":"feature","sha":SHA},"base":{"ref":"main","sha":SHA},
                    "merged":false,"draft":false,"mergeable":true,"mergeable_state":"clean"
                }))
            }),
        )
        .route(
            "/pulls/42/merge",
            put(|Json(body): Json<Value>| async move {
                assert_eq!(body, json!({"sha":SHA,"merge_method":"squash"}));
                Json(json!({"merged":true,"sha":"a".repeat(40)}))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let pr = github.fetch(URL).await.unwrap();
    let review: MergeRequest =
        serde_json::from_value(json!({"url":URL,"sha":SHA,"base":"main","method":"squash"}))
            .unwrap();
    let receipt: MergeResult = send(github.merge_request(&pr, &review).unwrap())
        .await
        .unwrap();
    assert!(receipt.merged);
    assert_eq!(receipt.sha, Some("a".repeat(40)));
    server.abort();
}
