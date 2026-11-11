//! Who a request comes from (ADR 0053, 0061, 0063, 0064). The operator authenticates with an HMAC
//! signature on the API listener or a browser session on the web listener, an agent with the
//! caller token of its shell, a command task with its task credential. Every admission decision
//! lives here; routes read only the outcome (`AuthenticatedOperator`, `routes::RequestCaller`).

use std::{path::Path, sync::Arc};

use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_agent::{caller::Caller, caller_tokens::CALLER_TOKEN_HEADER};
use rushdino_common::{CredentialsConfig, Result};
use rushdino_security::{
    auth_hmac::{verify_request, AuthError, NonceCache},
    browser_session::{LaunchTokens, SessionKey},
};

use crate::{
    api_routes::{self, Access},
    commands::http::TASK_TOKEN_HEADER,
    middleware::BODY_MAX_BYTES,
    state::AppState,
};

/// The operator's HMAC secret and the nonces it has seen.
pub struct HmacAuthState {
    pub secret: Vec<u8>,
    pub nonce_cache: Arc<NonceCache>,
}

impl HmacAuthState {
    pub fn new(secret: Vec<u8>) -> Self {
        Self {
            secret,
            nonce_cache: Arc::new(NonceCache::new()),
        }
    }
}

/// `credentials` with an API secret: the one it carries (the macOS app hands its own per launch),
/// else the credentials file's, written there first when the file has none. Operator
/// authentication has no off switch.
pub(crate) fn with_operator_secret(
    credentials: Arc<CredentialsConfig>,
    credentials_path: &Path,
) -> Result<Arc<CredentialsConfig>> {
    if credentials.api_secret().is_some() {
        return Ok(credentials);
    }
    let secret = CredentialsConfig::ensure_api_secret_at(credentials_path)?;
    let mut credentials = (*credentials).clone();
    credentials.api_secret = Some(secret);
    Ok(Arc::new(credentials))
}

/// The signing key of an API secret: hex-decoded when it is hex, else its bytes.
pub(crate) fn secret_bytes(secret: &str) -> Vec<u8> {
    hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec())
}

pub const BROWSER_SESSION_HEADER: &str = "x-rushdino-session";
const SESSION_PROTOCOL_PREFIX: &str = "rushdino-session.";

/// Launch tokens and the session signing key of the web listener (ADR 0063).
pub struct BrowserSessions {
    launch: LaunchTokens,
    key: SessionKey,
}

impl BrowserSessions {
    pub fn new(api_secret: &[u8]) -> Self {
        Self {
            launch: LaunchTokens::default(),
            key: SessionKey::derive(api_secret),
        }
    }

    /// A one-time launch token for the operator to open the workspace with.
    pub fn issue_launch_token(&self) -> String {
        self.launch.issue()
    }

    /// Spends a launch token; true only for a live, unused one.
    pub fn redeem_launch_token(&self, token: &str) -> bool {
        self.launch.redeem(token)
    }

    fn start(&self) -> String {
        self.key.issue(rushdino_common::time::unix_secs())
    }

    fn admits(&self, token: &str) -> bool {
        let now = rushdino_common::time::unix_secs();
        self.key.verify(token, now)
    }
}

/// Marks an API request the web listener admitted on a browser session.
#[derive(Debug, Clone, Copy)]
pub struct BrowserSessionRequest;

/// Authenticates every request to the API router.
///
/// `/healthz` is open. A caller token runs as its agent and reaches only the routes marked for
/// agents, and Main's also those marked for Main; a browser session (set by the web listener) or a valid HMAC signature is the operator;
/// a task credential reaches only the command routes.
pub async fn auth_middleware(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_owned();
    if path == "/healthz" {
        return next.run(request).await;
    }

    // An agent's caller token authenticates its request on its own (ADR 0061). A token that does
    // not resolve is refused, never treated as the operator.
    if let Some(token) = request.headers().get(CALLER_TOKEN_HEADER) {
        if request.headers().contains_key(header::AUTHORIZATION)
            || request.headers().contains_key(TASK_TOKEN_HEADER)
            || request
                .extensions()
                .get::<BrowserSessionRequest>()
                .is_some()
        {
            return (StatusCode::UNAUTHORIZED, "ambiguous credentials").into_response();
        }
        let caller = token
            .to_str()
            .ok()
            .and_then(|token| state.runtime.caller_tokens().resolve(token));
        let Some(caller) = caller else {
            return (
                StatusCode::UNAUTHORIZED,
                "unknown, revoked or expired caller token",
            )
                .into_response();
        };
        if let Some(refusal) = caller_refusal(&request, &caller) {
            return refusal;
        }
        let mut request = request;
        request
            .extensions_mut()
            .insert(crate::routes::AuthenticatedCaller(caller));
        // The token stands in for the operator's signature on the agent and Main routes, which
        // narrow the call to the agent.
        request
            .extensions_mut()
            .insert(state.orchestration.principal());
        return next.run(request).await;
    }

    if request
        .extensions()
        .get::<BrowserSessionRequest>()
        .is_some()
    {
        let mut request = request;
        request
            .extensions_mut()
            .insert(state.orchestration.principal());
        return next.run(request).await;
    }

    // Task credentials are validated by the command routes and nowhere else.
    if request.headers().contains_key(TASK_TOKEN_HEADER) {
        if !path.starts_with("/api/commands/v1/") {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "task_credential_not_accepted"})),
            )
                .into_response();
        }
        if request.headers().contains_key(header::AUTHORIZATION) {
            return (StatusCode::UNAUTHORIZED, "ambiguous credentials").into_response();
        }
        return next.run(request).await;
    }

    let Some(auth_value) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
    else {
        return (StatusCode::UNAUTHORIZED, "missing Authorization header").into_response();
    };
    let method = request.method().as_str().to_owned();
    // Buffer the body so we can hash it, then reconstruct the request.
    let (mut parts, body) = request.into_parts();
    let body_bytes = match axum::body::to_bytes(body, BODY_MAX_BYTES).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::BAD_REQUEST, "failed to read request body").into_response(),
    };
    let result = verify_request(
        &auth_value,
        rushdino_common::time::unix_secs(),
        &method,
        &path,
        &body_bytes,
        &state.hmac_auth.secret,
        &state.hmac_auth.nonce_cache,
    );
    match result {
        Ok(()) => {
            parts.extensions.insert(state.orchestration.principal());
            next.run(Request::from_parts(
                parts,
                axum::body::Body::from(body_bytes),
            ))
            .await
        }
        Err(e) => {
            tracing::warn!("hmac auth rejected: {e}");
            let msg = match e {
                AuthError::TimestampExpired => "timestamp out of window",
                AuthError::ReplayedNonce => "replayed nonce",
                AuthError::InvalidSignature => "invalid signature",
                _ => "unauthorized",
            };
            (StatusCode::UNAUTHORIZED, msg).into_response()
        }
    }
}

/// Why `caller` may not call the route a request matched, if it may not: any agent reaches an
/// `Agent` route (ADR 0063), a background session only one that reads (ADR 0013), and only Main
/// itself a `Main` route (ADR 0064). Everything else, an unmatched path included, is the
/// operator's.
fn caller_refusal(request: &Request, caller: &Caller) -> Option<Response> {
    let Some(path) = request.extensions().get::<MatchedPath>() else {
        return Some(operator_only());
    };
    let (method, path) = (request.method(), path.as_str());
    match api_routes::access(method, path) {
        Access::Agent if caller.reads_only() && !api_routes::reads(method, path) => {
            Some(read_only())
        }
        Access::Agent => None,
        Access::Main if caller.is_main() => None,
        Access::Main | Access::Operator => Some(operator_only()),
    }
}

fn read_only() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "error": rushdino_agent::caller::READ_ONLY,
            "message": "A background session only reads; this caller token cannot change anything.",
        })),
    )
        .into_response()
}

fn operator_only() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "error": "operator_only",
            "message": "This route is the operator's (some are also Main's); this caller token cannot call it.",
        })),
    )
        .into_response()
}

/// Admits an `/api/*` request on the web listener: it needs an explicit session credential and
/// carries no caller token. Returns the refusal, or marks the request as a browser session.
pub(crate) fn admit_browser_api(
    sessions: &BrowserSessions,
    request: &mut Request,
) -> Option<Response> {
    let headers = request.headers_mut();
    if headers.contains_key(CALLER_TOKEN_HEADER) {
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                "caller tokens are not accepted by the web workspace",
            )
                .into_response(),
        );
    }
    headers.remove(header::AUTHORIZATION);
    headers.remove(TASK_TOKEN_HEADER);
    let session = take_browser_session(request);
    request.headers_mut().remove(header::COOKIE);
    if request.uri().path() != "/healthz"
        && !session
            .as_deref()
            .is_some_and(|token| sessions.admits(token))
    {
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                "no browser session: open the workspace with `rushdino open`",
            )
                .into_response(),
        );
    }
    request.extensions_mut().insert(BrowserSessionRequest);
    None
}

/// Exchanges `?launch=<token>` for a session in the redirect fragment, never a cookie.
pub(crate) fn launch(sessions: &BrowserSessions, request: &Request) -> Option<Response> {
    if !matches!(*request.method(), Method::GET | Method::HEAD)
        || request.uri().path().starts_with("/api/")
        || request.uri().path().starts_with("/studio-frame/")
    {
        return None;
    }
    let token = request.uri().query()?.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        (name == "launch").then_some(value)
    })?;
    if request.uri().path().starts_with("//") || request.uri().path().contains('\\') {
        return Some((StatusCode::BAD_REQUEST, "invalid launch path").into_response());
    }
    if !sessions.redeem_launch_token(token) {
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                "This launch link is invalid, already used or expired. Run `rushdino open` for a new one.",
            )
                .into_response(),
        );
    }
    let location = format!(
        "{}#rushdino-session={}",
        request.uri().path(),
        sessions.start()
    );
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&location).unwrap_or(HeaderValue::from_static("/")),
    );
    Some(response)
}

/// Consume transport credentials before API routes can observe or echo them.
fn take_browser_session(request: &mut Request) -> Option<String> {
    let websocket = request.uri().path() == "/api/ws/dictation"
        && request
            .headers()
            .get(header::UPGRADE)
            .is_some_and(|v| v == "websocket");
    let headers = request.headers_mut();
    let mut tokens: Vec<String> = headers
        .get_all(BROWSER_SESSION_HEADER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(str::to_owned)
        .collect();
    headers.remove(BROWSER_SESSION_HEADER);
    let mut protocols = Vec::new();
    for value in headers.get_all(header::SEC_WEBSOCKET_PROTOCOL) {
        for protocol in value.to_str().ok()?.split(',').map(str::trim) {
            if let Some(token) = protocol.strip_prefix(SESSION_PROTOCOL_PREFIX) {
                if websocket {
                    tokens.push(token.to_owned());
                }
            } else {
                protocols.push(protocol.to_owned());
            }
        }
    }
    headers.remove(header::SEC_WEBSOCKET_PROTOCOL);
    if !protocols.is_empty() {
        headers.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_str(&protocols.join(", ")).ok()?,
        );
    }
    (tokens.len() == 1).then(|| tokens.remove(0))
}
