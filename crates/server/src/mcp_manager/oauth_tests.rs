//! Signing in to an MCP server against a mock authorization server and protected resource.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rushdino_common::config::{McpOAuthClient, McpOAuthGrant};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::*;

/// A token request's form and its `Authorization` header.
type TokenRequest = (HashMap<String, String>, Option<String>);

#[derive(Clone, Default)]
struct Mock {
    base: Arc<Mutex<String>>,
    /// The `code_challenge` the "browser" saw, checked against the verifier.
    challenge: Arc<Mutex<String>>,
    registrations: Arc<Mutex<Vec<Value>>>,
    token_requests: Arc<Mutex<Vec<TokenRequest>>>,
    revoked: Arc<Mutex<Vec<String>>>,
    /// Leave `registration_endpoint` out of the metadata.
    no_registration: Arc<Mutex<bool>>,
    /// Name another issuer in the metadata.
    wrong_issuer: Arc<Mutex<bool>>,
    /// Say the server takes client ID metadata documents.
    metadata_documents: Arc<Mutex<bool>>,
    /// Say the token endpoint takes only client secrets, as Supabase's does.
    secrets_only: Arc<Mutex<bool>>,
    /// Refuse token requests with 200 and an `error`, as GitHub does.
    refuses_with_ok: Arc<Mutex<bool>>,
}

impl Mock {
    fn base(&self) -> String {
        self.base.lock().unwrap().clone()
    }
}

async fn resource_metadata(State(mock): State<Mock>) -> Json<Value> {
    let base = mock.base();
    Json(json!({
        "resource": format!("{base}/mcp"),
        // Google writes its issuer with a trailing slash.
        "authorization_servers": [format!("{base}/")],
        "scopes_supported": ["files.read", "files.write"],
    }))
}

async fn server_metadata(State(mock): State<Mock>) -> Json<Value> {
    let base = mock.base();
    let mut metadata = json!({
        "issuer": if *mock.wrong_issuer.lock().unwrap() { "https://elsewhere.example".to_owned() } else { base.clone() },
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "revocation_endpoint": format!("{base}/revoke"),
        "code_challenge_methods_supported": ["plain", "S256"],
        "token_endpoint_auth_methods_supported": ["client_secret_post", "client_secret_basic", "none"],
        "authorization_response_iss_parameter_supported": true,
    });
    if *mock.no_registration.lock().unwrap() {
        metadata
            .as_object_mut()
            .unwrap()
            .remove("registration_endpoint");
    }
    if *mock.metadata_documents.lock().unwrap() {
        metadata["client_id_metadata_document_supported"] = Value::Bool(true);
    }
    if *mock.secrets_only.lock().unwrap() {
        metadata["token_endpoint_auth_methods_supported"] =
            json!(["client_secret_basic", "client_secret_post"]);
    }
    Json(metadata)
}

async fn register(State(mock): State<Mock>, Json(body): Json<Value>) -> Response {
    mock.registrations.lock().unwrap().push(body.clone());
    let answer = match body["token_endpoint_auth_method"].as_str() {
        Some("none") => {
            json!({ "client_id": "dynamic-client", "token_endpoint_auth_method": "none" })
        }
        // Like Supabase: a secret, and the method left unsaid.
        _ => json!({ "client_id": "dynamic-client", "client_secret": "dynamic-secret" }),
    };
    (StatusCode::CREATED, Json(answer)).into_response()
}

async fn token(
    State(mock): State<Mock>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let basic = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    mock.token_requests
        .lock()
        .unwrap()
        .push((form.clone(), basic));
    let refusal_status = if *mock.refuses_with_ok.lock().unwrap() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    let refused = |error: &str| {
        (
            refusal_status,
            Json(json!({ "error": error, "error_description": "mock refused" })),
        )
            .into_response()
    };
    if form.get("resource") != Some(&format!("{}/mcp", mock.base())) {
        return refused("invalid_target");
    }
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if challenge != *mock.challenge.lock().unwrap()
                || form.get("code").map(String::as_str) != Some("code-1")
            {
                return refused("invalid_grant");
            }
            Json(json!({
                "access_token": "access-1",
                "token_type": "Bearer",
                "expires_in": 3600,
                "refresh_token": "refresh-1",
                "scope": "files.read",
            }))
            .into_response()
        }
        Some("refresh_token")
            if form.get("refresh_token").map(String::as_str) == Some("refresh-1") =>
        {
            Json(
                json!({ "access_token": "access-2", "token_type": "bearer", "expires_in": "1800" }),
            )
            .into_response()
        }
        _ => refused("invalid_grant"),
    }
}

async fn revoke_token(
    State(mock): State<Mock>,
    Form(form): Form<HashMap<String, String>>,
) -> StatusCode {
    mock.revoked
        .lock()
        .unwrap()
        .push(form.get("token").cloned().unwrap_or_default());
    StatusCode::OK
}

async fn serve(mock: Mock) -> String {
    let router = Router::new()
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(server_metadata),
        )
        .route("/register", post(register))
        .route("/token", post(token))
        .route("/revoke", post(revoke_token))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    *mock.base.lock().unwrap() = base.clone();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    base
}

const REDIRECT: &str = "http://127.0.0.1:53682/callback";

fn query(url: &str) -> HashMap<String, String> {
    Url::parse(url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

/// What the browser does: the operator approves, the server sends a code back.
fn approve(mock: &Mock, auth_url: &str, iss: Option<&str>) -> String {
    let asked = query(auth_url);
    *mock.challenge.lock().unwrap() = asked["code_challenge"].clone();
    let mut back = Url::parse(REDIRECT).unwrap();
    back.query_pairs_mut()
        .append_pair("code", "code-1")
        .append_pair("state", &asked["state"]);
    if let Some(iss) = iss {
        back.query_pairs_mut().append_pair("iss", iss);
    }
    back.into()
}

#[tokio::test]
async fn signs_in_with_a_registered_client_and_renews_and_revokes() {
    let mock = Mock::default();
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");

    let (pending, auth_url) = begin(&http, "files", &url, &[], &HashMap::new(), REDIRECT)
        .await
        .unwrap();
    assert!(
        auth_url.starts_with(&format!("{base}/authorize?")),
        "{auth_url}"
    );
    let asked = query(&auth_url);
    assert_eq!(asked["response_type"], "code");
    assert_eq!(asked["client_id"], "dynamic-client");
    assert_eq!(asked["redirect_uri"], REDIRECT);
    assert_eq!(asked["code_challenge_method"], "S256");
    assert_eq!(asked["resource"], url);
    // No scopes configured: what the server advertises.
    assert_eq!(asked["scope"], "files.read files.write");
    assert!(
        !asked.contains_key("access_type"),
        "Google-only parameters stay with Google"
    );
    let registration = mock.registrations.lock().unwrap()[0].clone();
    assert_eq!(registration["redirect_uris"], json!([REDIRECT]));
    assert_eq!(registration["application_type"], "native");
    assert_eq!(registration["token_endpoint_auth_method"], "none");

    let grant = finish(
        &http,
        &pending,
        &approve(&mock, &auth_url, Some(&base)),
        1_000,
    )
    .await
    .unwrap();
    assert_eq!(grant.url, url);
    assert_eq!(
        grant.issuer, base,
        "the trailing slash is not part of the issuer"
    );
    assert_eq!(grant.resource, url);
    assert_eq!(grant.client_id, "dynamic-client");
    assert_eq!(grant.token_endpoint_auth_method, "none");
    assert_eq!(grant.access_token, "access-1");
    assert_eq!(grant.refresh_token.as_deref(), Some("refresh-1"));
    assert_eq!(grant.expires_at, Some(4_600));
    assert_eq!(grant.scopes, ["files.read"]);
    assert!(fresh(&grant, 4_500));
    assert!(!fresh(&grant, 4_550), "renewed a minute before it expires");
    let (form, basic) = mock.token_requests.lock().unwrap()[0].clone();
    assert_eq!(form["redirect_uri"], REDIRECT);
    assert_eq!(form["client_id"], "dynamic-client");
    assert!(basic.is_none());

    let renewed = refresh(&http, &grant, 5_000).await.unwrap();
    assert_eq!(renewed.access_token, "access-2");
    assert_eq!(
        renewed.refresh_token.as_deref(),
        Some("refresh-1"),
        "a refresh that brings no new refresh token keeps the old one"
    );
    assert_eq!(renewed.expires_at, Some(6_800));

    let gone = McpOAuthGrant {
        refresh_token: Some("revoked".into()),
        ..grant.clone()
    };
    assert!(matches!(
        refresh(&http, &gone, 5_000).await,
        Err(RefreshError::SignInRequired(_))
    ));

    revoke(&http, &renewed).await.unwrap();
    assert_eq!(*mock.revoked.lock().unwrap(), ["refresh-1"]);
}

#[tokio::test]
async fn a_pre_registered_client_with_a_secret_authenticates_itself() {
    let mock = Mock::default();
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");
    let clients = HashMap::from([(
        base.clone(),
        McpOAuthClient {
            client_id: "desktop.apps.example".into(),
            client_secret: Some("desktop-secret".into()),
        },
    )]);
    let wanted = vec!["files.read".to_owned()];

    let (pending, auth_url) = begin(&http, "files", &url, &wanted, &clients, REDIRECT)
        .await
        .unwrap();
    assert!(mock.registrations.lock().unwrap().is_empty());
    let asked = query(&auth_url);
    assert_eq!(asked["client_id"], "desktop.apps.example");
    assert_eq!(asked["scope"], "files.read");
    assert!(!asked.contains_key("client_secret"));

    let grant = finish(&http, &pending, &approve(&mock, &auth_url, Some(&base)), 0)
        .await
        .unwrap();
    assert_eq!(grant.token_endpoint_auth_method, "client_secret_post");
    assert_eq!(grant.client_secret.as_deref(), Some("desktop-secret"));
    let (form, _) = mock.token_requests.lock().unwrap()[0].clone();
    assert_eq!(form["client_secret"], "desktop-secret");

    let basic = McpOAuthGrant {
        token_endpoint_auth_method: "client_secret_basic".into(),
        ..grant
    };
    refresh(&http, &basic, 0).await.unwrap();
    let (form, header) = mock.token_requests.lock().unwrap()[1].clone();
    assert!(!form.contains_key("client_secret"));
    assert!(header.is_some_and(|header| header.starts_with("Basic ")));
}

#[tokio::test]
async fn a_server_that_takes_metadata_documents_gets_rushdinos() {
    let mock = Mock::default();
    *mock.metadata_documents.lock().unwrap() = true;
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");
    let wanted = vec!["files.read".to_owned(), "offline_access".to_owned()];

    let (pending, auth_url) = begin(&http, "files", &url, &wanted, &HashMap::new(), REDIRECT)
        .await
        .unwrap();
    assert!(
        mock.registrations.lock().unwrap().is_empty(),
        "nothing is registered when the document says who RushDino is"
    );
    let asked = query(&auth_url);
    assert_eq!(asked["client_id"], CLIENT_METADATA_URL);
    assert_eq!(asked["scope"], "files.read offline_access");
    assert_eq!(
        asked["prompt"], "consent",
        "offline access needs consent to bring a refresh token"
    );

    let grant = finish(&http, &pending, &approve(&mock, &auth_url, Some(&base)), 0)
        .await
        .unwrap();
    assert_eq!(grant.client_id, CLIENT_METADATA_URL);
    assert_eq!(grant.token_endpoint_auth_method, "none");
    assert_eq!(grant.client_secret, None);
    let (form, basic) = mock.token_requests.lock().unwrap()[0].clone();
    assert_eq!(form["client_id"], CLIENT_METADATA_URL);
    assert!(basic.is_none());

    // A client the operator saved for the issuer still comes first.
    let clients = HashMap::from([(
        base.clone(),
        McpOAuthClient {
            client_id: "saved".into(),
            client_secret: None,
        },
    )]);
    let (_, auth_url) = begin(&http, "files", &url, &[], &clients, REDIRECT)
        .await
        .unwrap();
    let asked = query(&auth_url);
    assert_eq!(asked["client_id"], "saved");
    assert!(!asked.contains_key("prompt"), "no offline access asked");
}

#[tokio::test]
async fn registers_with_a_secret_where_the_server_takes_only_secrets() {
    let mock = Mock::default();
    *mock.secrets_only.lock().unwrap() = true;
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");

    let (pending, auth_url) = begin(&http, "files", &url, &[], &HashMap::new(), REDIRECT)
        .await
        .unwrap();
    let registration = mock.registrations.lock().unwrap()[0].clone();
    assert_eq!(
        registration["token_endpoint_auth_method"],
        "client_secret_basic"
    );
    let asked = query(&auth_url);
    assert!(!asked.contains_key("client_secret"));

    let grant = finish(&http, &pending, &approve(&mock, &auth_url, Some(&base)), 0)
        .await
        .unwrap();
    assert_eq!(grant.token_endpoint_auth_method, "client_secret_basic");
    assert_eq!(grant.client_secret.as_deref(), Some("dynamic-secret"));
    let (form, basic) = mock.token_requests.lock().unwrap()[0].clone();
    assert!(!form.contains_key("client_secret"));
    assert!(basic.is_some_and(|header| header.starts_with("Basic ")));
}

/// The published document is the one RushDino names, and lets the desktop's sign-in come back.
#[test]
fn the_published_client_document_matches_rushdino() {
    let document: Value =
        serde_json::from_str(include_str!("../../../../deploy/pages/oauth/client.json")).unwrap();
    assert_eq!(document["client_id"], CLIENT_METADATA_URL);
    assert_eq!(document["token_endpoint_auth_method"], "none");
    assert!(document.get("client_secret").is_none());
    let published = Url::parse(CLIENT_METADATA_URL).unwrap();
    let logo = Url::parse(document["logo_uri"].as_str().unwrap()).unwrap();
    assert_eq!(origin_of(&logo), origin_of(&published));
    let redirects = strings(document.get("redirect_uris"));
    assert!(!redirects.is_empty());
    for redirect in redirects {
        // Any port: the desktop listens on one the system picks (RFC 8252 §7.3).
        let path = Url::parse(&redirect).unwrap().path().to_owned();
        assert_eq!(
            format!("http://127.0.0.1:53682{path}"),
            REDIRECT,
            "{redirect}"
        );
        check_loopback_redirect(&redirect).unwrap();
    }
}

#[tokio::test]
async fn refuses_answers_that_are_not_this_sign_ins() {
    let mock = Mock::default();
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");
    let (pending, auth_url) = begin(&http, "files", &url, &[], &HashMap::new(), REDIRECT)
        .await
        .unwrap();
    let good = approve(&mock, &auth_url, Some(&base));

    let refused = |result: OAuthResult<McpOAuthGrant>| match result {
        Err(OAuthError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let other_state = good.replace(&pending.state, "someone-elses");
    assert!(refused(finish(&http, &pending, &other_state, 0).await).contains("another sign-in"));
    let mix_up = approve(&mock, &auth_url, Some("https://attacker.example"));
    assert!(refused(finish(&http, &pending, &mix_up, 0).await).contains("attacker.example"));
    // The server says it names itself in every answer (RFC 9207), so an answer without is refused.
    let unnamed = approve(&mock, &auth_url, None);
    assert!(refused(finish(&http, &pending, &unnamed, 0).await).contains("does not say"));
    let elsewhere = good.replace("127.0.0.1:53682", "127.0.0.1:1");
    assert!(refused(finish(&http, &pending, &elsewhere, 0).await).contains("another address"));
    let denied = format!(
        "{REDIRECT}?error=access_denied&state={}&iss={}",
        pending.state, base
    );
    assert!(refused(finish(&http, &pending, &denied, 0).await).contains("access_denied"));
    assert!(mock.token_requests.lock().unwrap().is_empty());

    finish(&http, &pending, &good, 0).await.unwrap();
}

#[tokio::test]
async fn a_refusal_sent_with_200_is_still_a_refusal() {
    let mock = Mock::default();
    *mock.refuses_with_ok.lock().unwrap() = true;
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");
    let (pending, auth_url) = begin(&http, "files", &url, &[], &HashMap::new(), REDIRECT)
        .await
        .unwrap();
    let stale = approve(&mock, &auth_url, Some(&base)).replace("code-1", "code-0");

    match finish(&http, &pending, &stale, 0).await {
        Err(OAuthError::Refused(message)) => {
            assert!(message.contains("invalid_grant: mock refused"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn says_what_is_missing_before_the_browser_opens() {
    let mock = Mock::default();
    let base = serve(mock.clone()).await;
    let http = reqwest::Client::new();
    let url = format!("{base}/mcp");

    let not_loopback = begin(
        &http,
        "files",
        &url,
        &[],
        &HashMap::new(),
        "https://example.com/cb",
    )
    .await;
    assert!(matches!(not_loopback, Err(OAuthError::Refused(_))));

    *mock.no_registration.lock().unwrap() = true;
    match begin(&http, "files", &url, &[], &HashMap::new(), REDIRECT).await {
        Err(OAuthError::ClientRequired { issuer }) => assert_eq!(issuer, base),
        other => panic!(
            "expected ClientRequired, got {:?}",
            other.map(|(_, url)| url)
        ),
    }

    *mock.wrong_issuer.lock().unwrap() = true;
    match discover(&http, &url).await {
        Err(OAuthError::Refused(message)) => {
            assert!(message.contains("another issuer"), "{message}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }

    // Metadata of one server does not sign in to another path of the same host.
    match discover(&http, &format!("{base}/other")).await {
        Err(OAuthError::Refused(message)) => {
            assert!(message.contains("say where to sign in"), "{message}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn reads_bearer_challenges_and_issuers() {
    let challenge = r#"Bearer error="invalid_token", resource_metadata="https://gmailmcp.googleapis.com/.well-known/oauth-protected-resource/list_labels", scope="a b""#;
    assert_eq!(
        challenge_param(challenge, "resource_metadata").as_deref(),
        Some("https://gmailmcp.googleapis.com/.well-known/oauth-protected-resource/list_labels")
    );
    assert_eq!(challenge_param(challenge, "scope").as_deref(), Some("a b"));
    assert_eq!(challenge_param(challenge, "realm"), None);
    assert_eq!(
        challenge_param(
            r#"bearer realm=mcp, resource_metadata="x\"y""#,
            "resource_metadata"
        )
        .as_deref(),
        Some("x\"y")
    );
    assert_eq!(challenge_param(r#"Basic realm="x""#, "realm"), None);

    assert_eq!(
        normalize_issuer("https://accounts.google.com/"),
        "https://accounts.google.com"
    );
    assert_eq!(
        normalize_issuer("https://login.example/tenant/"),
        "https://login.example/tenant"
    );

    let server = Url::parse("https://gmailmcp.googleapis.com/mcp/v1").unwrap();
    assert!(covers("https://gmailmcp.googleapis.com/mcp/v1", &server));
    assert!(covers("https://gmailmcp.googleapis.com/mcp", &server));
    assert!(!covers("https://gmailmcp.googleapis.com/mc", &server));
    assert!(!covers("https://drivemcp.googleapis.com/mcp/v1", &server));
}

#[test]
fn github_clients_send_their_secret_in_the_form() {
    let server = |issuer: &str| AuthServer {
        issuer: issuer.to_owned(),
        authorization_endpoint: format!("{issuer}/authorize"),
        token_endpoint: format!("{issuer}/access_token"),
        registration_endpoint: None,
        revocation_endpoint: None,
        token_endpoint_auth_methods: Vec::new(),
        iss_parameter_supported: true,
        client_metadata_documents: false,
    };
    let client = McpOAuthClient {
        client_id: "Ov23li".into(),
        client_secret: Some("secret".into()),
    };
    let github = pre_registered(&client, &server(GITHUB_ISSUER));
    assert_eq!(github.auth_method, "client_secret_post");
    let other = pre_registered(&client, &server("https://auth.example"));
    assert_eq!(other.auth_method, "client_secret_basic");
    let public = McpOAuthClient {
        client_secret: None,
        ..client
    };
    assert_eq!(
        pre_registered(&public, &server(GITHUB_ISSUER)).auth_method,
        "none"
    );
}
