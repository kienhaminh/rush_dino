//! Studios run sandboxed with their revision's own policy (ADR 0035). Writes
//! `$CARGO_TARGET_TMPDIR/studios.json`.
//!
//! Failure modes this guards:
//! - a Studio document is served with the app policy, or without `sandbox`, so
//!   its code would run in the operator's origin;
//! - a direct `/api/.../files/` read escapes the Studio policy;
//! - a revision awaiting approval or rejected is served;
//! - approved network domains do not reach the policy;
//! - an opaque-origin frame reaches `/api/*`, or writes through `/studio-frame/`;
//! - a frame path leaves its revision, or works without its revision's key;
//! - a frame opens as a top-level page, where its policy no longer sandboxes it.
use reqwest::{header, Method, StatusCode};
use serde_json::{json, Value};

use super::web_host::{free_port, write_config, SECRET};
use crate::support::{self, signed::Signed};

const INDEX: &str =
    "<!doctype html><script>document.title='studio'</script><script src=\"app.js\"></script>";

/// Case name, method, path, request headers and the expected status.
type Refusal<'a> = (
    &'a str,
    Method,
    &'a str,
    Vec<(&'a str, &'a str)>,
    StatusCode,
);

fn manifest(network: &[&str]) -> String {
    json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "permissions": {"network": network},
    })
    .to_string()
}

#[tokio::test]
async fn studio_frames_are_sandboxed_with_their_revision_policy() {
    let home = tempfile::tempdir().expect("home");
    let assets = tempfile::tempdir().expect("assets");
    std::fs::write(assets.path().join("index.html"), "<!doctype html>").expect("index");
    let api_port = free_port().await;
    let web_port = free_port().await;
    write_config(
        home.path(),
        api_port,
        json!({
            "enabled": true,
            "host": "127.0.0.1",
            "port": web_port,
            "assets_dir": assets.path(),
        }),
    );
    let server = support::server::start_server(home.path(), api_port, SECRET).await;
    let api = Signed::new(format!("http://127.0.0.1:{api_port}"), SECRET);
    let web_base = format!("http://127.0.0.1:{web_port}");
    let host = format!("127.0.0.1:{web_port}");
    let same_origin = format!("http://{host}");
    support::server::wait_until("web listener", || async {
        reqwest::get(format!("{web_base}/")).await.ok().map(|_| ())
    })
    .await;
    let client = reqwest::Client::new();
    // The browser holds a session from a launch link (ADR 0063).
    let launch = api.post("/api/web/launch-tokens", json!({})).await;
    let session = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!(
            "{web_base}/?launch={}",
            launch["token"].as_str().unwrap()
        ))
        .send()
        .await
        .expect("launch")
        .headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .strip_prefix("/#rushdino-session=")
        .unwrap()
        .to_owned();
    let web = |method: Method, path: &str, headers: &[(&str, &str)], body: Option<Value>| {
        let mut request = client
            .request(method, format!("{web_base}{path}"))
            .header(header::HOST, &host)
            .header("x-rushdino-session", &session);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        async move {
            let response = request.send().await.expect("web request");
            let status = response.status();
            let headers = response.headers().clone();
            (status, headers, response.text().await.expect("body"))
        }
    };
    let opaque = [("origin", "null"), ("sec-fetch-site", "cross-site")];
    let mut evidence = Vec::new();

    let status = client
        .get(format!("http://127.0.0.1:{api_port}/api/studios"))
        .send()
        .await
        .expect("unsigned request")
        .status();
    evidence.push(json!({"case": "unsigned API list", "status": status.as_u16()}));
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let first = api
        .post(
            "/api/studios/music/revisions",
            json!({"files": {
                "studio.json": manifest(&[]),
                "index.html": INDEX,
                "app.js": "globalThis.ready = true;",
            }}),
        )
        .await;
    evidence.push(json!({"case": "publish without permissions", "revision": first}));
    assert_eq!(first["status"], "ready");
    assert_eq!(first["active"], true);
    let key = api.get("/api/studios/music").await["frameKey"]
        .as_str()
        .expect("frame key")
        .to_owned();
    let frame = |revision: i64, key: &str, file: &str| {
        format!("/studio-frame/music/{revision}/{key}/{file}")
    };

    // A frame's revision capability works without the shell's session credential.
    let response = client
        .get(format!("{web_base}{}", frame(1, &key, "index.html")))
        .header("origin", "null")
        .header("sec-fetch-site", "cross-site")
        .send()
        .await
        .expect("unauthenticated frame");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.text().await.expect("frame body");
    let policy = headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    evidence.push(
        json!({"case": "opaque frame document", "status": status.as_u16(), "policy": policy}),
    );
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert!(policy.starts_with("sandbox allow-scripts;"), "{policy}");
    assert!(policy.contains("connect-src 'none'"), "{policy}");
    assert!(
        policy.contains("script-src 'self' 'unsafe-inline';"),
        "{policy}"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(!headers.contains_key("x-rushdino-studio-csp"));

    let (status, headers, _) = web(Method::GET, &frame(1, &key, "app.js"), &opaque, None).await;
    evidence.push(json!({"case": "opaque frame script", "status": status.as_u16()}));
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );

    let (status, headers, _) = web(
        Method::GET,
        "/api/studios/music/revisions/1/files/index.html",
        &[],
        None,
    )
    .await;
    let direct = headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    evidence
        .push(json!({"case": "direct API file read", "status": status.as_u16(), "policy": direct}));
    assert_eq!(status, StatusCode::OK);
    assert!(direct.starts_with("sandbox allow-scripts;"), "{direct}");

    let widened = api
        .post(
            "/api/studios/music/revisions",
            json!({"files": {"studio.json": manifest(&["cdn.jsdelivr.net"])}}),
        )
        .await;
    evidence.push(json!({"case": "publish widened network", "revision": widened}));
    assert_eq!(widened["status"], "awaiting_approval");
    let (status, _) = api
        .call(
            Method::GET,
            "/api/studios/music/revisions/2/files/index.html",
            None,
        )
        .await;
    evidence.push(json!({"case": "file awaiting approval", "status": status.as_u16()}));
    assert_eq!(status, StatusCode::NOT_FOUND);
    let detail = api.get("/api/studios/music").await;
    assert_eq!(
        detail["frameKey"],
        key.as_str(),
        "the active revision keeps its key"
    );
    let (status, headers, _) = web(Method::GET, &frame(2, &key, "index.html"), &opaque, None).await;
    evidence.push(json!({"case": "frame with another revision's key", "status": status.as_u16()}));
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .starts_with("sandbox;"));

    let (status, _, body) = web(
        Method::POST,
        "/api/studios/music/revisions/2/decision",
        &[
            ("origin", same_origin.as_str()),
            ("sec-fetch-site", "same-origin"),
        ],
        Some(json!({"decision": "approve"})),
    )
    .await;
    evidence.push(json!({"case": "operator approves in browser", "status": status.as_u16()}));
    assert_eq!(status, StatusCode::OK, "{body}");
    let key = api.get("/api/studios/music").await["frameKey"]
        .as_str()
        .expect("frame key")
        .to_owned();
    let (status, headers, _) = web(Method::GET, &frame(2, &key, "index.html"), &opaque, None).await;
    assert_eq!(status, StatusCode::OK);
    let approved = headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    evidence.push(json!({"case": "approved frame policy", "policy": approved}));
    assert!(
        approved.contains("connect-src https://cdn.jsdelivr.net;"),
        "{approved}"
    );

    let document = frame(2, &key, "index.html");
    let traversal = frame(2, &key, "%2e%2e/studio.json");
    let missing = frame(2, &key, "missing.js");
    let latest = format!("/studio-frame/music/latest/{key}/index.html");
    let wrong_key = frame(2, "not-the-key", "index.html");
    let keyless = "/studio-frame/music/2/index.html";
    let refusals: Vec<Refusal> = vec![
        (
            "opaque frame reads the API",
            Method::GET,
            "/api/studios",
            opaque.to_vec(),
            StatusCode::FORBIDDEN,
        ),
        (
            "opaque frame writes through the frame route",
            Method::POST,
            &document,
            opaque.to_vec(),
            StatusCode::FORBIDDEN,
        ),
        (
            "foreign origin frame",
            Method::GET,
            &document,
            vec![
                ("origin", "https://evil.example"),
                ("sec-fetch-site", "cross-site"),
            ],
            StatusCode::FORBIDDEN,
        ),
        (
            "encoded traversal",
            Method::GET,
            &traversal,
            opaque.to_vec(),
            StatusCode::NOT_FOUND,
        ),
        (
            "missing file",
            Method::GET,
            &missing,
            opaque.to_vec(),
            StatusCode::NOT_FOUND,
        ),
        (
            "non-numeric revision",
            Method::GET,
            &latest,
            opaque.to_vec(),
            StatusCode::NOT_FOUND,
        ),
        (
            "wrong frame key",
            Method::GET,
            &wrong_key,
            opaque.to_vec(),
            StatusCode::NOT_FOUND,
        ),
        (
            "frame without a key",
            Method::GET,
            keyless,
            opaque.to_vec(),
            StatusCode::NOT_FOUND,
        ),
        (
            "frame opened as a top-level page",
            Method::GET,
            &document,
            vec![("sec-fetch-dest", "document"), ("sec-fetch-site", "none")],
            StatusCode::FORBIDDEN,
        ),
        (
            "file route opened as a top-level page",
            Method::GET,
            "/api/studios/music/revisions/2/files/index.html",
            vec![("sec-fetch-dest", "document"), ("sec-fetch-site", "none")],
            StatusCode::FORBIDDEN,
        ),
    ];
    for (case, method, path, headers, expected) in refusals {
        let (status, _, _) = web(method, path, &headers, None).await;
        evidence.push(json!({"case": case, "status": status.as_u16()}));
        assert_eq!(status, expected, "{case}");
    }

    let detail = api.get("/api/studios/music").await;
    assert_eq!(detail["activeRevision"], 2);
    assert_eq!(
        detail["approvedPermissions"]["network"],
        json!(["cdn.jsdelivr.net"])
    );
    let rolled_back = api
        .post("/api/studios/music/revisions/1/activate", json!({}))
        .await;
    assert_eq!(rolled_back["active"], true);
    let (status, _) = api.call(Method::DELETE, "/api/studios/music", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(api.get("/api/studios").await["studios"]
        .as_array()
        .unwrap()
        .is_empty());

    server.kill().await;
    support::server::write_artifact("studios.json", &json!({ "cases": evidence }));
}
