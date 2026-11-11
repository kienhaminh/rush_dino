//! The browser workspace listener serves the frontend and admits same-origin API
//! calls from loopback or a Tailscale Serve name that carry its browser session
//! credential, which only a one-time launch link starts, while the API listener keeps
//! requiring HMAC (ADR 0063). Writes `$CARGO_TARGET_TMPDIR/web_host.json`.
//!
//! Failure modes this guards (negative cases first):
//! - an API request without a session, or with a forged same-origin `Origin`, an
//!   altered credential, a caller token or a cookie-only request, is admitted;
//! - a launch link works twice, works with an unknown token or from another site,
//!   or leaves its token in the address bar;
//! - a session is issued as an ambient cookie, or its transport reaches an API route;
//! - an unsigned request reaches the API listener once the web listener exists;
//! - a foreign `Host`, a cross-site `Origin`, or a Funnel request is admitted;
//! - a write without `Origin` is admitted (form posts and non-browser clients);
//! - a path outside the assets directory is served;
//! - the server binds the web listener to a public address.
use std::{path::Path, process::Stdio, time::Duration};

use reqwest::{header, Method, StatusCode};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::support::{self, signed::Signed};

pub(crate) const SECRET: &str = "web-host-e2e-secret";
const TAILNET_HOST: &str = "box.tailnet-e2e.ts.net";
const INDEX: &str = "<!doctype html><title>RushDino web e2e</title>";

pub(crate) async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port");
    listener.local_addr().expect("addr").port()
}

pub(crate) fn write_config(home: &Path, api_port: u16, web: Value) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.port = api_port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    let mut value = serde_json::to_value(config).expect("serialize config");
    value["web"] = web;
    let config: AppConfig = serde_json::from_value(value).expect("decode config");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..CredentialsConfig::default()
    }
    .save_to_path(&home.join("credentials.toml"))
    .expect("save credentials");
}

/// Case name, method, path, `Host`, extra headers and the expected status.
type Refusal = (
    &'static str,
    Method,
    &'static str,
    String,
    Vec<(&'static str, String)>,
    StatusCode,
);

struct Probe {
    client: reqwest::Client,
    base: String,
    port: u16,
}

impl Probe {
    async fn send(
        &self,
        method: Method,
        path: &str,
        host: &str,
        extra: &[(&str, &str)],
        body: Option<Value>,
    ) -> (StatusCode, reqwest::header::HeaderMap, String) {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base))
            .header(header::HOST, host);
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("web request");
        let status = response.status();
        let headers = response.headers().clone();
        (status, headers, response.text().await.expect("body"))
    }

    fn local(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

#[tokio::test]
async fn web_listener_admits_only_same_origin_tailnet_and_loopback_requests() {
    let home = tempfile::tempdir().expect("home");
    let assets = tempfile::tempdir().expect("assets");
    std::fs::write(assets.path().join("index.html"), INDEX).expect("index");
    std::fs::write(assets.path().join("app.js"), "console.log(1)").expect("app.js");
    let panel_assets = assets.path().join("openui/assets");
    std::fs::create_dir_all(&panel_assets).expect("panel assets directory");
    std::fs::write(
        assets.path().join("openui/panel.html"),
        "<!doctype html><title>Interactive panel</title>",
    )
    .expect("panel document");
    std::fs::write(panel_assets.join("panel.js"), "globalThis.panel = true;")
        .expect("panel script");
    std::fs::write(panel_assets.join("style.css"), "body { color: black; }")
        .expect("panel stylesheet");
    std::fs::write(panel_assets.join("config.json"), "{}").expect("non-panel asset");
    std::fs::write(home.path().join("secret.txt"), "outside").expect("outside file");
    let api_port = free_port().await;
    let web_port = free_port().await;
    write_config(
        home.path(),
        api_port,
        json!({
            "enabled": true,
            "host": "127.0.0.1",
            "port": web_port,
            "allowed_hosts": [TAILNET_HOST],
            "assets_dir": assets.path(),
        }),
    );
    let server = support::server::start_server(home.path(), api_port, SECRET).await;
    let web = Probe {
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client"),
        base: format!("http://127.0.0.1:{web_port}"),
        port: web_port,
    };
    support::server::wait_until("web listener", || async {
        reqwest::get(format!("{}/", web.base))
            .await
            .ok()
            .map(|_| ())
    })
    .await;

    let mut evidence = Vec::new();
    let mut record = |case: &str, status: StatusCode| {
        evidence.push(json!({ "case": case, "status": status.as_u16() }));
    };

    let (status, headers, body) = web.send(Method::GET, "/", &web.local(), &[], None).await;
    record("index on loopback", status);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));

    for path in ["/chat", "/projects/example", "/settings/models?tab=active"] {
        let (status, headers, body) = web.send(Method::GET, path, &web.local(), &[], None).await;
        record("workspace route", status);
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(body, INDEX, "{path}");
        assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    }
    let (status, headers, body) = web
        .send(Method::HEAD, "/chat/conversation", &web.local(), &[], None)
        .await;
    record("workspace route HEAD", status);
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(headers[header::CONTENT_LENGTH], INDEX.len().to_string());
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    for path in ["/chat/missing.js", "/chatty", "/chat/%2e%2e/secret.txt"] {
        let (status, _, _) = web.send(Method::GET, path, &web.local(), &[], None).await;
        record("missing or unsafe route", status);
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    let (status, headers, _) = web
        .send(Method::GET, "/app.js", TAILNET_HOST, &[], None)
        .await;
    record("asset via tailnet name", status);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );

    let opaque = [("origin", "null"), ("sec-fetch-site", "cross-site")];
    let (status, headers, body) = web
        .send(
            Method::GET,
            "/openui/panel.html",
            &web.local(),
            &opaque,
            None,
        )
        .await;
    record("opaque iframe panel document", status);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "<!doctype html><title>Interactive panel</title>");
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src blob:; img-src 'self' data:; connect-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");

    let (status, headers, body) = web
        .send(
            Method::HEAD,
            "/openui/panel.html",
            &web.local(),
            &opaque,
            None,
        )
        .await;
    record("opaque iframe panel document HEAD", status);
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");

    for (path, content_type) in [
        ("/openui/assets/panel.js", "text/javascript; charset=utf-8"),
        ("/openui/assets/style.css", "text/css; charset=utf-8"),
    ] {
        let (status, headers, _) = web
            .send(Method::GET, path, &web.local(), &opaque, None)
            .await;
        record("opaque iframe panel asset", status);
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers[header::CONTENT_TYPE], content_type, "{path}");
        assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    }

    let (status, _, body) = web
        .send(
            Method::HEAD,
            "/openui/assets/style.css",
            &web.local(),
            &[("sec-fetch-site", "cross-site")],
            None,
        )
        .await;
    record("panel stylesheet HEAD without Origin", status);
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());

    let panel_refusals: [Refusal; 6] = [
        (
            "opaque iframe cannot read application shell",
            Method::GET,
            "/",
            web.local(),
            opaque
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            StatusCode::FORBIDDEN,
        ),
        (
            "opaque iframe cannot read backend API",
            Method::GET,
            "/api/config",
            web.local(),
            opaque
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            StatusCode::FORBIDDEN,
        ),
        (
            "opaque iframe cannot read other OpenUI assets",
            Method::GET,
            "/openui/assets/config.json",
            web.local(),
            opaque
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            StatusCode::FORBIDDEN,
        ),
        (
            "foreign origin cannot read panel document",
            Method::GET,
            "/openui/panel.html",
            web.local(),
            vec![
                ("origin", "https://evil.example".to_owned()),
                ("sec-fetch-site", "cross-site".to_owned()),
            ],
            StatusCode::FORBIDDEN,
        ),
        (
            "foreign host cannot read panel document",
            Method::GET,
            "/openui/panel.html",
            "evil.example".to_owned(),
            opaque
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            StatusCode::MISDIRECTED_REQUEST,
        ),
        (
            "funnel cannot read panel document",
            Method::GET,
            "/openui/panel.html",
            TAILNET_HOST.to_owned(),
            vec![
                ("origin", "null".to_owned()),
                ("sec-fetch-site", "cross-site".to_owned()),
                ("tailscale-funnel-request", "?1".to_owned()),
            ],
            StatusCode::FORBIDDEN,
        ),
    ];
    for (case, method, path, host, headers, expected) in panel_refusals {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let (status, _, _) = web.send(method, path, &host, &headers, None).await;
        record(case, status);
        assert_eq!(status, expected, "{case}");
    }

    let (status, _, _) = web
        .send(
            Method::POST,
            "/openui/panel.html",
            &web.local(),
            &opaque,
            Some(json!({})),
        )
        .await;
    record("opaque iframe cannot POST panel document", status);
    assert_eq!(status, StatusCode::FORBIDDEN);

    let origin = format!("https://{TAILNET_HOST}");
    let same_origin = [
        ("origin", origin.as_str()),
        ("sec-fetch-site", "same-origin"),
    ];
    for (case, method, extra) in [
        ("API read without a session", Method::GET, vec![]),
        (
            "forged same-origin write without a session",
            Method::PATCH,
            same_origin.to_vec(),
        ),
        (
            "caller token on the web listener",
            Method::GET,
            vec![("x-rushdino-caller-token", "rdct_not-a-session")],
        ),
    ] {
        let body = (method == Method::PATCH).then(|| json!({ "log_level": "warn" }));
        let (status, _, text) = web
            .send(method, "/api/config", TAILNET_HOST, &extra, body)
            .await;
        record(case, status);
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}: {text}");
    }

    let api = Signed::new(format!("http://127.0.0.1:{api_port}"), SECRET);
    let launch_token = || async {
        api.post("/api/web/launch-tokens", json!({})).await["token"]
            .as_str()
            .expect("launch token")
            .to_owned()
    };
    let token = launch_token().await;
    let (status, _, _) = web
        .send(
            Method::GET,
            &format!("/?launch={token}"),
            TAILNET_HOST,
            &[("sec-fetch-site", "cross-site")],
            None,
        )
        .await;
    record("launch link from another site", status);
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (case, path) in [
        ("unknown launch token", "/?launch=rdlt_unknown".to_owned()),
        (
            "launch token on an API path",
            format!("/api/config?launch={token}"),
        ),
    ] {
        let (status, headers, _) = web.send(Method::GET, &path, TAILNET_HOST, &[], None).await;
        record(case, status);
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}");
        assert!(!headers.contains_key(header::SET_COOKIE), "{case}");
    }

    let (status, headers, _) = web
        .send(
            Method::GET,
            &format!("/?launch={token}"),
            TAILNET_HOST,
            &[("sec-fetch-site", "none")],
            None,
        )
        .await;
    record("launch link", status);
    assert_eq!(status, StatusCode::SEE_OTHER, "the refusals spent nothing");
    assert!(!headers.contains_key(header::SET_COOKIE));
    let session = headers[header::LOCATION]
        .to_str()
        .expect("redirect")
        .strip_prefix("/#rushdino-session=")
        .expect("session in fragment")
        .to_owned();
    let cookie = format!("rushdino_session_{web_port}={session}");
    let (status, _, _) = web
        .send(
            Method::GET,
            "/api/config",
            TAILNET_HOST,
            &[("cookie", &cookie)],
            None,
        )
        .await;
    record("cookie-only request is refused", status);
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = web
        .send(
            Method::GET,
            &format!("/?launch={token}"),
            TAILNET_HOST,
            &[],
            None,
        )
        .await;
    record("launch link used twice", status);
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A different last hex digit: a fixed one would leave every sixteenth signature unchanged.
    let last = if session.ends_with('0') { '1' } else { '0' };
    let altered = format!("{}{last}", &session[..session.len() - 1]);
    assert_ne!(altered, session);
    let refused_sessions = [
        ("altered session", altered.clone(), vec![]),
        (
            "session with a caller token",
            session.clone(),
            vec![("x-rushdino-caller-token", "rdct_not-a-session")],
        ),
    ];
    for (case, session, mut extra) in refused_sessions {
        extra.push(("x-rushdino-session", session.as_str()));
        let (status, _, _) = web
            .send(Method::GET, "/api/config", TAILNET_HOST, &extra, None)
            .await;
        record(case, status);
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}");
    }

    let (status, _, body) = web
        .send(
            Method::GET,
            "/api/config",
            TAILNET_HOST,
            &[("x-rushdino-session", &session)],
            None,
        )
        .await;
    record("API read with a session via tailnet name", status);
    assert_eq!(status, StatusCode::OK, "{body}");
    let config: Value = serde_json::from_str(&body).expect("config json");
    assert_eq!(config["web"]["port"], web_port);

    let (status, _, body) = web
        .send(
            Method::PATCH,
            "/api/config",
            TAILNET_HOST,
            &[
                ("origin", &origin),
                ("sec-fetch-site", "same-origin"),
                ("x-rushdino-session", &session),
            ],
            Some(json!({ "log_level": "debug" })),
        )
        .await;
    record("same-origin write with a session via tailnet name", status);
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, _, _) = web
        .send(
            Method::PATCH,
            "/api/config",
            TAILNET_HOST,
            &[("x-rushdino-session", &session)],
            Some(json!({ "log_level": "warn" })),
        )
        .await;
    record("write with a session but no origin", status);
    assert_eq!(status, StatusCode::FORBIDDEN, "Origin stays the CSRF check");

    let (status, _, _) = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{api_port}/api/config"))
        .header("x-rushdino-session", &session)
        .send()
        .await
        .map(|r| (r.status(), (), ()))
        .expect("api request");
    record("browser session on the API listener", status);
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let gateway_token = launch_token().await;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/web/launch-tokens/redeem",
            Some(json!({ "token": gateway_token })),
        )
        .await;
    record("dev gateway redeems a launch token", status);
    assert_eq!(status, StatusCode::OK);
    let (status, body) = api
        .call(
            Method::POST,
            "/api/web/launch-tokens/redeem",
            Some(json!({ "token": gateway_token })),
        )
        .await;
    record("dev gateway redeems it twice", status);
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"], "launch_token_invalid");

    let (status, _, _) = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{api_port}/api/config"))
        .send()
        .await
        .map(|r| (r.status(), (), ()))
        .expect("api request");
    record("unsigned request on the API listener", status);
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let refusals: [Refusal; 7] = [
        (
            "foreign host",
            Method::GET,
            "/",
            "evil.example".to_owned(),
            vec![],
            StatusCode::MISDIRECTED_REQUEST,
        ),
        (
            "cross-site origin",
            Method::GET,
            "/api/config",
            TAILNET_HOST.to_owned(),
            vec![("origin", "https://evil.example".to_owned())],
            StatusCode::FORBIDDEN,
        ),
        (
            "cross-site fetch",
            Method::GET,
            "/api/config",
            TAILNET_HOST.to_owned(),
            vec![("sec-fetch-site", "cross-site".to_owned())],
            StatusCode::FORBIDDEN,
        ),
        (
            "write without origin",
            Method::PATCH,
            "/api/config",
            TAILNET_HOST.to_owned(),
            vec![],
            StatusCode::FORBIDDEN,
        ),
        (
            "funnel request",
            Method::GET,
            "/",
            TAILNET_HOST.to_owned(),
            vec![("tailscale-funnel-request", "?1".to_owned())],
            StatusCode::FORBIDDEN,
        ),
        (
            "path outside the assets",
            Method::GET,
            "/%2e%2e/secret.txt",
            web.local(),
            vec![],
            StatusCode::NOT_FOUND,
        ),
        (
            "missing asset",
            Method::GET,
            "/missing.js",
            web.local(),
            vec![],
            StatusCode::NOT_FOUND,
        ),
    ];
    for (case, method, path, host, headers, expected) in refusals {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let body = (method == Method::PATCH).then(|| json!({ "log_level": "warn" }));
        let (status, _, _) = web.send(method, path, &host, &headers, body).await;
        record(case, status);
        assert_eq!(status, expected, "{case}");
    }

    assert_eq!(api.get("/api/config").await["log_level"], "debug");
    server.kill().await;
    support::server::write_artifact("web_host.json", &json!({ "cases": evidence }));
}

#[tokio::test]
async fn web_listener_refuses_a_public_bind_address() {
    let home = tempfile::tempdir().expect("home");
    let api_port = free_port().await;
    write_config(
        home.path(),
        api_port,
        json!({ "enabled": true, "host": "0.0.0.0", "port": free_port().await }),
    );
    let output = tokio::time::timeout(
        Duration::from_secs(60),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server"))
            .env("RUSHDINO_HOME", home.path())
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .expect("server exits")
    .expect("run server");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "started on 0.0.0.0");
    assert!(stderr.contains("tailscale serve"), "{stderr}");
}

/// Transport credentials are consumed at the web boundary, never echoed by routes.
#[tokio::test]
async fn explicit_session_transports_are_narrow_and_stripped() {
    use axum::{body::Body, extract::Request, routing::get, Router};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use rushdino_security::auth_hmac::compute_hmac;
    use rushdino_security::browser_session::SessionKey;
    use std::sync::Arc;
    use tower::ServiceExt;

    let sessions = Arc::new(rushdino_server::request_auth::BrowserSessions::new(
        SECRET.as_bytes(),
    ));
    let config = rushdino_common::config::WebConfig {
        port: 5183,
        ..Default::default()
    };
    let app = Router::new()
        .route(
            "/api/echo",
            get(|request: Request| async move {
                assert!(!request.headers().contains_key("x-rushdino-session"));
                assert!(!request.headers().contains_key("cookie"));
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/api/ws/dictation",
            get(|request: Request| async move {
                assert!(!request.headers().contains_key("x-rushdino-session"));
                assert!(!request.headers().contains_key("sec-websocket-protocol"));
                StatusCode::NO_CONTENT
            }),
        );
    let app = rushdino_server::web_host::router(app, &config, sessions.clone()).unwrap();
    let launch = sessions.issue_launch_token();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/studio-frame/music/1/key/index.html?launch={launch}"
                ))
                .header("host", "localhost:5183")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(!response.headers().contains_key("location"));
    for path in ["//evil.example", "/\\evil.example"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("{path}?launch={launch}"))
                    .header("host", "localhost:5183")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(!response.headers().contains_key("location"));
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/tasks?launch={launch}"))
                .header("host", "localhost:5183")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(response.headers()["location"]
        .to_str()
        .unwrap()
        .starts_with("/tasks#rushdino-session="));
    assert!(!response.headers().contains_key("set-cookie"));
    let token = SessionKey::derive(SECRET.as_bytes()).issue(rushdino_common::time::unix_secs());
    let protocol = format!("rushdino-session.{token}");
    let cookie = format!("rushdino_session_5183={token}");
    let legacy_key = URL_SAFE_NO_PAD
        .decode(compute_hmac(
            SECRET.as_bytes(),
            "rushdino browser session v1",
        ))
        .unwrap();
    let legacy_body = format!(
        "rdbs1.{}.{}",
        rushdino_common::time::unix_secs() + 3600,
        "ab".repeat(16)
    );
    let legacy_signature = URL_SAFE_NO_PAD
        .decode(compute_hmac(&legacy_key, &legacy_body))
        .unwrap();
    let legacy = format!("{legacy_body}.{}", hex::encode(legacy_signature));
    let legacy_protocol = format!("rushdino-session.{legacy}");
    for (case, path, headers, expected) in [
        (
            "correctly signed legacy cookie replayed as a header with unchanged API secret",
            "/api/echo",
            vec![("x-rushdino-session", legacy.as_str())],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "correctly signed legacy cookie replayed as a WebSocket protocol with unchanged API secret",
            "/api/ws/dictation",
            vec![("upgrade", "websocket"), ("sec-websocket-protocol", legacy_protocol.as_str())],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "header",
            "/api/echo",
            vec![("x-rushdino-session", token.as_str())],
            StatusCode::NO_CONTENT,
        ),
        (
            "cookie only",
            "/api/echo",
            vec![("cookie", cookie.as_str())],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "protocol on HTTP",
            "/api/echo",
            vec![("sec-websocket-protocol", protocol.as_str())],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "dictation protocol",
            "/api/ws/dictation",
            vec![
                ("upgrade", "websocket"),
                ("sec-websocket-protocol", protocol.as_str()),
            ],
            StatusCode::NO_CONTENT,
        ),
        (
            "duplicate transports",
            "/api/ws/dictation",
            vec![
                ("upgrade", "websocket"),
                ("sec-websocket-protocol", protocol.as_str()),
                ("x-rushdino-session", token.as_str()),
            ],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "caller with protocol",
            "/api/ws/dictation",
            vec![
                ("upgrade", "websocket"),
                ("sec-websocket-protocol", protocol.as_str()),
                ("x-rushdino-caller-token", "agent"),
            ],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "cookie on dictation",
            "/api/ws/dictation",
            vec![("upgrade", "websocket"), ("cookie", cookie.as_str())],
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let mut request = Request::builder()
            .uri(path)
            .header("host", "localhost:5183");
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{case}");
    }
}
