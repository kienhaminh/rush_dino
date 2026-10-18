//! Browser workspace listener (ADR 0031).
//!
//! Serves the built frontend and admits same-origin `/api/*` calls as the
//! operator, the way the loopback Bun gateway signs them. Only loopback and
//! Tailscale addresses may be bound; Tailscale Funnel requests are refused.

use std::{
    net::IpAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self as axum_middleware, Next},
    response::{IntoResponse, Response},
    Router,
};
use ipnet::IpNet;

use rushdino_common::{config::WebConfig, AppError, Result};

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

/// Marks an API request admitted by the web listener's origin checks.
#[derive(Debug, Clone, Copy)]
pub struct WebGatewayRequest;

const FUNNEL_HEADER: &str = "tailscale-funnel-request";
const TAILNET_V4: &str = "100.64.0.0/10";
const TAILNET_V6: &str = "fd7a:115c:a1e0::/48";
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";
const PANEL_CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src blob:; img-src 'self' data:; connect-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

#[derive(Clone)]
struct WebHost {
    hosts: Arc<Vec<String>>,
    assets: Arc<Assets>,
}

enum Assets {
    Embedded,
    Directory(PathBuf),
}

/// Whether this build carries a frontend.
pub fn has_embedded_assets() -> bool {
    !EMBEDDED_ASSETS.is_empty()
}

/// Refuses bind addresses outside loopback and the Tailscale ranges.
pub fn validate_bind(config: &WebConfig) -> Result<()> {
    let host = config.host.trim();
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(());
    }
    let ip: IpAddr = host.trim_matches(['[', ']']).parse().map_err(|_| {
        AppError::Validation(format!(
            "web.host must be an IP address, got {:?}",
            config.host
        ))
    })?;
    let tailnet = [TAILNET_V4, TAILNET_V6]
        .iter()
        .filter_map(|net| net.parse::<IpNet>().ok())
        .any(|net| net.contains(&ip));
    if ip.is_loopback() || tailnet {
        return Ok(());
    }
    Err(AppError::Validation(format!(
        "web.host {ip} is neither loopback nor a Tailscale address; the browser workspace has no \
         login of its own, so expose it with `tailscale serve` instead"
    )))
}

/// The lowercase `Host` values admitted as the operator workspace.
pub fn operator_hosts(config: &WebConfig) -> Vec<String> {
    let port = config.port;
    let mut hosts = vec![format!("localhost:{port}"), format!("127.0.0.1:{port}")];
    for host in &config.allowed_hosts {
        let host = host.trim().to_ascii_lowercase();
        if !host.is_empty() {
            hosts.push(format!("{host}:{port}"));
            hosts.push(host);
        }
    }
    hosts
}

/// Wraps the API router with the web listener's admission and asset serving.
pub fn router(app: Router, config: &WebConfig) -> Result<Router> {
    validate_bind(config)?;
    let assets = match &config.assets_dir {
        Some(dir) => {
            let dir = dir.canonicalize().map_err(|e| {
                AppError::Validation(format!("web.assets_dir {}: {e}", dir.display()))
            })?;
            Assets::Directory(dir)
        }
        None => Assets::Embedded,
    };
    let state = WebHost {
        hosts: Arc::new(operator_hosts(config)),
        assets: Arc::new(assets),
    };
    let fallback_state = state.clone();
    Ok(app
        .fallback(move |request: Request| {
            let state = fallback_state.clone();
            async move { serve_asset(&state.assets, request).await }
        })
        .layer(axum_middleware::from_fn_with_state(state, admit)))
}

async fn admit(State(state): State<WebHost>, mut request: Request, next: Next) -> Response {
    let refusal = check(&state, &mut request);
    let panel_document = refusal.is_none()
        && matches!(*request.method(), Method::GET | Method::HEAD)
        && request.uri().path() == "/openui/panel.html";
    let mut response = match refusal {
        None => next.run(request).await,
        Some(refusal) => refusal,
    };
    secure(response.headers_mut(), panel_document);
    response
}

/// Returns the refusal, or `None` when the request is admitted.
fn check(state: &WebHost, request: &mut Request) -> Option<Response> {
    let headers = request.headers();
    if headers.contains_key(FUNNEL_HEADER) {
        return Some(text(StatusCode::FORBIDDEN, "Forbidden"));
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_ascii_lowercase)
        .filter(|host| state.hosts.iter().any(|allowed| allowed == host))
    else {
        return Some(text(StatusCode::MISDIRECTED_REQUEST, "Misdirected Request"));
    };
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let same_origin =
        origin.is_some_and(|o| o == format!("http://{host}") || o == format!("https://{host}"));
    let read_only = matches!(*request.method(), Method::GET | Method::HEAD);
    if read_only
        && is_panel_asset(request.uri().path())
        && (origin.is_none() || origin == Some("null"))
    {
        return None;
    }
    if origin.is_some() && !same_origin {
        return Some(text(StatusCode::FORBIDDEN, "Forbidden"));
    }
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if site != "same-origin" && site != "none" {
            return Some(text(StatusCode::FORBIDDEN, "Forbidden"));
        }
    }
    let path = request.uri().path();
    if !(path.starts_with("/api/") || path == "/healthz") {
        if !read_only {
            let mut refusal = text(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
            refusal
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
            return Some(refusal);
        }
        return None;
    }
    if !read_only && !same_origin {
        return Some(text(StatusCode::FORBIDDEN, "Forbidden"));
    }
    let headers = request.headers_mut();
    headers.remove(header::AUTHORIZATION);
    headers.remove(crate::commands::http::TASK_TOKEN_HEADER);
    request.extensions_mut().insert(WebGatewayRequest);
    None
}

fn is_panel_asset(path: &str) -> bool {
    if path == "/openui/panel.html" {
        return true;
    }
    let Some(asset) = path.strip_prefix("/openui/assets/") else {
        return false;
    };
    let Some((name, extension)) = asset.rsplit_once('.') else {
        return false;
    };
    !name.is_empty()
        && matches!(extension, "js" | "css")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

async fn serve_asset(assets: &Assets, request: Request) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return text(StatusCode::NOT_FOUND, "Not Found");
    }
    let path = match request.uri().path() {
        "/" => "/index.html",
        path => path,
    };
    let bytes = match assets {
        Assets::Embedded => EMBEDDED_ASSETS
            .binary_search_by(|(route, _)| (*route).cmp(path))
            .ok()
            .map(|index| EMBEDDED_ASSETS[index].1.to_vec()),
        Assets::Directory(root) => read_inside(root, path).await,
    };
    let Some(bytes) = bytes else {
        return text(StatusCode::NOT_FOUND, "Not Found");
    };
    let length = bytes.len();
    let body = if request.method() == Method::HEAD {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(path)),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    response
}

async fn read_inside(root: &Path, path: &str) -> Option<Vec<u8>> {
    let relative = Path::new(path.trim_start_matches('/'));
    if path.contains(['%', '\\'])
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let file = root.join(relative).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    tokio::fs::read(file).await.ok()
}

fn content_type(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match extension.as_deref() {
        Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("ico") => "image/x-icon",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("txt") => "text/plain; charset=utf-8",
        Some("webp") => "image/webp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn text(status: StatusCode, message: &'static str) -> Response {
    (status, message).into_response()
}

fn secure(headers: &mut HeaderMap, panel_document: bool) {
    let cors: Vec<HeaderName> = headers
        .keys()
        .filter(|name| name.as_str().starts_with("access-control-"))
        .cloned()
        .collect();
    for name in cors {
        headers.remove(name);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(if panel_document {
            PANEL_CONTENT_SECURITY_POLICY
        } else {
            CONTENT_SECURITY_POLICY
        }),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(if panel_document { "SAMEORIGIN" } else { "DENY" }),
    );
}
