//! Short-lived Railway-authorized pairing. No provider credentials are retained.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::state::AppState;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

const TTL: Duration = Duration::from_secs(300);
const CAPACITY: usize = 64;

#[derive(Default)]
pub(crate) struct RailwayPair {
    sessions: Mutex<HashMap<String, Session>>,
}
struct Session {
    secret: String,
    state: String,
    verifier: String,
    client_id: String,
    callback_port: u16,
    browser_proof: Option<String>,
    created: Instant,
    status: Status,
}
#[derive(PartialEq)]
enum Status {
    Pending,
    Verifying,
    Approved,
    Denied,
}
struct Config {
    callback: String,
    project: String,
    environment: String,
    service: String,
}
impl Config {
    fn load() -> Option<Self> {
        let project = std::env::var("RAILWAY_PROJECT_ID").ok()?;
        let environment = std::env::var("RAILWAY_ENVIRONMENT_ID").ok()?;
        let service = std::env::var("RAILWAY_SERVICE_ID").ok()?;
        let domain = std::env::var("RAILWAY_PUBLIC_DOMAIN").ok()?;
        if [project.as_str(), environment.as_str(), service.as_str()]
            .iter()
            .any(|v| uuid::Uuid::parse_str(v).is_err())
        {
            return None;
        }
        // Only Railway-generated domains, never a Host header, define the callback origin.
        if !domain.ends_with(".up.railway.app")
            || domain.len() > 253
            || !domain
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.')
        {
            return None;
        }
        let url = url::Url::parse(&format!("https://{domain}/api/railway/pair/callback")).ok()?;
        if url.host_str()? != domain {
            return None;
        }
        Some(Self {
            callback: url.to_string(),
            project,
            environment,
            service,
        })
    }
}
fn random() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
fn error(status: StatusCode, code: &'static str) -> Response {
    (status, Json(json!({"error": "Railway pairing unavailable or expired", "code": code, "retryable": false}))).into_response()
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct StartRequest {
    callback_port: u16,
}

pub(crate) async fn start(
    State(app): State<AppState>,
    Json(request): Json<StartRequest>,
) -> Response {
    let Some(config) = Config::load() else {
        return error(StatusCode::NOT_FOUND, "railway_pair_unavailable");
    };
    if request.callback_port < 1024 {
        return error(StatusCode::BAD_REQUEST, "railway_pair_invalid");
    }
    let id = random();
    let secret = random();
    let state = random();
    let verifier = random();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    // Reserve capacity before network I/O, including pending registrations.
    {
        let mut sessions = app.railway_pair.sessions.lock().await;
        sessions.retain(|_, s| s.created.elapsed() < TTL);
        if sessions.len() >= CAPACITY {
            return error(StatusCode::TOO_MANY_REQUESTS, "railway_pair_full");
        }
        sessions.insert(
            id.clone(),
            Session {
                secret: secret.clone(),
                state: state.clone(),
                verifier,
                client_id: String::new(),
                callback_port: request.callback_port,
                browser_proof: None,
                created: Instant::now(),
                status: Status::Verifying,
            },
        );
    }
    let result = crate::railway_identity::authorize_url(&config.callback, &state, &challenge).await;
    let mut sessions = app.railway_pair.sessions.lock().await;
    match result {
        Ok((authorize_url, client_id)) => {
            let Some(session) = sessions.get_mut(&id) else {
                return error(StatusCode::GONE, "railway_pair_expired");
            };
            if session.created.elapsed() >= TTL {
                sessions.remove(&id);
                return error(StatusCode::GONE, "railway_pair_expired");
            }
            session.client_id = client_id;
            session.status = Status::Pending;
            Json(json!({"requestId": id, "pollSecret": secret, "authorizeUrl": authorize_url}))
                .into_response()
        }
        Err(_) => {
            sessions.remove(&id);
            error(StatusCode::BAD_GATEWAY, "railway_authorization_unavailable")
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}
pub(crate) async fn callback(
    State(app): State<AppState>,
    Query(query): Query<Callback>,
) -> Response {
    let Some(config) = Config::load() else {
        return error(StatusCode::NOT_FOUND, "railway_pair_unavailable");
    };
    let Some(state) = query.state else {
        return error(StatusCode::BAD_REQUEST, "railway_pair_invalid");
    };
    let (id, verifier, client_id) = {
        let mut sessions = app.railway_pair.sessions.lock().await;
        sessions.retain(|_, s| s.created.elapsed() < TTL);
        let Some((id, session)) = sessions
            .iter_mut()
            .find(|(_, s)| s.state == state && s.status == Status::Pending)
        else {
            return error(StatusCode::BAD_REQUEST, "railway_pair_invalid");
        };
        session.status = Status::Verifying;
        (
            id.clone(),
            session.verifier.clone(),
            session.client_id.clone(),
        )
    };
    let approved = if query.error.is_some() {
        false
    } else if let Some(code) = query.code {
        crate::railway_identity::verify(
            &config.callback,
            &client_id,
            &code,
            &verifier,
            &config.project,
            &config.environment,
            &config.service,
        )
        .await
        .is_ok()
    } else {
        false
    };
    let mut sessions = app.railway_pair.sessions.lock().await;
    let Some(session) = sessions
        .get_mut(&id)
        .filter(|s| s.created.elapsed() < TTL && s.status == Status::Verifying)
    else {
        return error(StatusCode::GONE, "railway_pair_expired");
    };
    let mut redirect = url::Url::parse(&format!(
        "http://127.0.0.1:{}/callback",
        session.callback_port
    ))
    .expect("valid loopback URL");
    redirect.query_pairs_mut().append_pair("state", &id);
    if approved {
        let proof = random();
        session.browser_proof = Some(proof.clone());
        session.status = Status::Approved;
        redirect.query_pairs_mut().append_pair("code", &proof);
    } else {
        session.status = Status::Denied;
        redirect.query_pairs_mut().append_pair("error", "denied");
    }
    let mut response = Redirect::to(redirect.as_str()).into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        axum::http::header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    response
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PollRequest {
    request_id: String,
    poll_secret: String,
    browser_proof: Option<String>,
}
pub(crate) async fn poll(
    State(app): State<AppState>,
    Json(request): Json<PollRequest>,
) -> Response {
    let mut sessions = app.railway_pair.sessions.lock().await;
    sessions.retain(|_, s| s.created.elapsed() < TTL);
    let Some(session) = sessions
        .get_mut(&request.request_id)
        .filter(|s| s.secret == request.poll_secret)
    else {
        return error(StatusCode::NOT_FOUND, "railway_pair_invalid");
    };
    match session.status {
        Status::Pending | Status::Verifying => Json(json!({"status": "pending"})).into_response(),
        Status::Denied => {
            sessions.remove(&request.request_id);
            Json(json!({"status": "denied"})).into_response()
        }
        Status::Approved => {
            if session.browser_proof.as_deref() != request.browser_proof.as_deref()
                || request.browser_proof.is_none()
            {
                return error(StatusCode::NOT_FOUND, "railway_pair_invalid");
            }
            // Consume before awaiting database work so cancellation cannot issue twice.
            sessions.remove(&request.request_id);
            drop(sessions);
            match app.devices.create_railway_code().await {
                Ok(token) => Json(json!({"status": "approved", "token": token})).into_response(),
                Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "railway_pair_failed"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
        Router,
    };
    use rushdino_common::{init, AppConfig, CredentialsConfig};
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn app() -> (tempfile::TempDir, Router, AppState) {
        let home = tempfile::tempdir().unwrap();
        init::ensure_rushdino_dir_at(home.path()).unwrap();
        let config_path = home.path().join("config.toml");
        let credentials_path = home.path().join("credentials.toml");
        let mut config = AppConfig::load_from_path(&config_path).unwrap();
        config.local_clis.discover_system_paths = false;
        let credentials = CredentialsConfig::default();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&home.path().join("data.db"))
                .await
                .unwrap(),
        );
        let (app, state) = crate::build_app_with_state(
            Arc::new(config),
            Arc::new(credentials),
            config_path,
            credentials_path,
            pool,
        )
        .await
        .unwrap();
        (home, app, state)
    }
    async fn call(app: &Router, path: &str, body: &str) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        request
            .extensions_mut()
            .insert(crate::remote::Ingress::Remote);
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
    fn session(created: Instant) -> Session {
        Session {
            secret: "secret".into(),
            state: "state".into(),
            verifier: "verifier".into(),
            client_id: "client".into(),
            callback_port: 12345,
            browser_proof: Some("proof".into()),
            created,
            status: Status::Approved,
        }
    }
    #[tokio::test]
    async fn remote_poll_requires_browser_proof_and_issues_once() {
        let (_home, app, state) = app().await;
        state
            .railway_pair
            .sessions
            .lock()
            .await
            .insert("request".into(), session(Instant::now()));
        let path = "/api/railway/pair/poll";
        let (status, _) = call(
            &app,
            path,
            r#"{"requestId":"request","pollSecret":"secret","browserProof":"wrong"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let body = r#"{"requestId":"request","pollSecret":"secret","browserProof":"proof"}"#;
        let (status, value) = call(&app, path, body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["status"], "approved");
        let token = value["token"].as_str().unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]).verifying_key();
        state.devices.redeem(token, "test", &key).await.unwrap();
        assert!(state.devices.redeem(token, "replay", &key).await.is_err());
        assert_eq!(call(&app, path, body).await.0, StatusCode::NOT_FOUND);
        state
            .railway_pair
            .sessions
            .lock()
            .await
            .insert("request".into(), session(Instant::now() - TTL));
        assert_eq!(call(&app, path, body).await.0, StatusCode::NOT_FOUND);
        // An unrelated operator route is still protected on the same remote ingress.
        assert_eq!(
            call(&app, "/api/devices/connect-codes", "{}").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
}
