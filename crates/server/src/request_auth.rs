//! Who a request comes from (ADR 0053, 0061, 0063, 0064). The operator authenticates with an HMAC
//! signature on the API listener or a browser session on the web listener, an agent with the
//! caller token of its shell, a command task with its task credential. Every admission decision
//! lives here; routes read only the outcome (`AuthenticatedOperator`, `routes::RequestCaller`).

use std::{path::Path, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rushdino_common::{CredentialsConfig, Result};
use rushdino_security::{
    auth_hmac::{verify_request, AuthError, NonceCache},
    browser_session::{LaunchTokens, SessionKey},
};

use crate::{middleware::BODY_MAX_BYTES, state::AppState};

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
pub const TAILSCALE_FUNNEL_HEADER: &str = "tailscale-funnel-request";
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
/// `/healthz` and the desktop challenge-bound pairing handshake endpoints (`POST /api/pair/start`
/// and `POST /api/pair/complete`) are unauthenticated; `tailscale-funnel-request` is refused on
/// every route, and browser sessions cannot access `/api/pair/*`. Every other route is
/// Operator-only and requires a valid Operator HMAC signature or a browser session.
pub async fn auth_middleware(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if request.headers().contains_key(TAILSCALE_FUNNEL_HEADER) {
        return (StatusCode::FORBIDDEN, "tailscale funnel requests are forbidden").into_response();
    }

    let path = request.uri().path().to_owned();
    if path.starts_with("/api/pair/")
        && request
            .extensions()
            .get::<BrowserSessionRequest>()
            .is_some()
    {
        return (
            StatusCode::FORBIDDEN,
            "pairing is only available through the desktop app and CLI",
        )
            .into_response();
    }

    if path == "/healthz"
        || (*request.method() == Method::POST
            && matches!(path.as_str(), "/api/pair/start" | "/api/pair/complete"))
    {
        return next.run(request).await;
    }

    if request
        .extensions()
        .get::<BrowserSessionRequest>()
        .is_some()
    {
        let mut request = request;
        request.extensions_mut().insert(state.operator.principal());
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
            parts.extensions.insert(state.operator.principal());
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

/// Admits an `/api/*` request on the web listener: it needs an explicit session credential and
/// carries no caller token. Returns the refusal, or marks the request as a browser session.
pub(crate) fn admit_browser_api(
    sessions: &BrowserSessions,
    request: &mut Request,
) -> Option<Response> {
    let headers = request.headers_mut();
    if headers.contains_key("x-rushdino-caller-token") {
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                "caller tokens are not accepted by the web workspace",
            )
                .into_response(),
        );
    }
    headers.remove(header::AUTHORIZATION);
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
