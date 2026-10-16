//! The browser workspace listener serves the frontend and admits same-origin API
//! calls from loopback or a Tailscale Serve name, while the API listener keeps
//! requiring HMAC. Writes `$CARGO_TARGET_TMPDIR/web_host.json`.
//!
//! Failure modes this guards:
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

const SECRET: &str = "web-host-e2e-secret";
const TAILNET_HOST: &str = "box.tailnet-e2e.ts.net";
const INDEX: &str = "<!doctype html><title>RushDino web e2e</title>";

async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port");
    listener.local_addr().expect("addr").port()
}

fn write_config(home: &Path, api_port: u16, web: Value) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.port = api_port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.security.hmac_auth_enabled = true;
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
        client: reqwest::Client::new(),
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

    let (status, headers, _) = web
        .send(Method::GET, "/app.js", TAILNET_HOST, &[], None)
        .await;
    record("asset via tailnet name", status);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );

    let (status, _, body) = web
        .send(Method::GET, "/api/config", TAILNET_HOST, &[], None)
        .await;
    record("unsigned API read via tailnet name", status);
    assert_eq!(status, StatusCode::OK, "{body}");
    let config: Value = serde_json::from_str(&body).expect("config json");
    assert_eq!(config["web"]["port"], web_port);

    let origin = format!("https://{TAILNET_HOST}");
    let (status, _, body) = web
        .send(
            Method::PATCH,
            "/api/config",
            TAILNET_HOST,
            &[("origin", &origin), ("sec-fetch-site", "same-origin")],
            Some(json!({ "log_level": "debug" })),
        )
        .await;
    record("same-origin write via tailnet name", status);
    assert_eq!(status, StatusCode::OK, "{body}");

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

    let api = Signed::new(format!("http://127.0.0.1:{api_port}"), SECRET);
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
