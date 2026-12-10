//! Signing the operator in to an MCP server with OAuth, as MCP authorization asks
//! (2025-06-18 onward): protected resource metadata (RFC 9728) names the authorization server,
//! whose metadata (RFC 8414, or OpenID discovery) gives the endpoints; the client is, in this
//! order, one the operator registered for that server, RushDino's client ID metadata document
//! where the server takes one (CIMD), or one registered on the spot (RFC 7591); the browser
//! leg uses PKCE (S256), names the MCP server as the token's resource (RFC 8707), and the
//! answer must come from the expected issuer (RFC 9207).
//!
//! The browser comes back to a loopback address on the operator's computer (the desktop
//! listens there and passes the whole redirect URL on), so the server may run elsewhere.

use std::{collections::HashMap, time::Duration};

use reqwest::{header, StatusCode};
use rushdino_auth::oauth_pkce::{generate_pkce, random_state};
use rushdino_common::config::{McpOAuthClient, McpOAuthGrant};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;

use super::client::CLIENT_NAME;

const METADATA_TIMEOUT: Duration = Duration::from_secs(15);
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// Refresh this long before the server says the access token expires.
pub(super) const EXPIRY_MARGIN_SECS: i64 = 60;
const GOOGLE_ISSUER: &str = "https://accounts.google.com";
/// GitHub's metadata names no token endpoint auth methods, so RFC 8414 would mean HTTP Basic,
/// but GitHub documents the client secret in the form.
const GITHUB_ISSUER: &str = "https://github.com/login/oauth";
/// RushDino's client ID metadata document: its URL is the `client_id` wherever an authorization
/// server takes one, so no client is registered per sign-in. Published from
/// `deploy/pages/oauth/client.json` (see `deploy/pages/README.md`).
pub(crate) const CLIENT_METADATA_URL: &str =
    "https://kienhaminh.github.io/rush_dino/oauth/client.json";

/// Why a sign-in could not go on.
#[derive(Debug)]
pub(crate) enum OAuthError {
    /// The authorization server registers no clients itself, and the operator has added none.
    ClientRequired { issuer: String },
    /// The server, the authorization server or the browser's answer refused it.
    Refused(String),
    /// The authorization server could not be reached or answered something unusable.
    Other(anyhow::Error),
}

impl std::fmt::Display for OAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ClientRequired { issuer } => write!(
                f,
                "{issuer} does not register apps by itself: add an OAuth client for it first"
            ),
            Self::Refused(message) => f.write_str(message),
            Self::Other(err) => write!(f, "{err:#}"),
        }
    }
}

impl From<anyhow::Error> for OAuthError {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err)
    }
}

impl From<reqwest::Error> for OAuthError {
    fn from(err: reqwest::Error) -> Self {
        Self::Other(err.into())
    }
}

type OAuthResult<T> = Result<T, OAuthError>;

/// What an authorization server's metadata says, as far as RushDino uses it.
#[derive(Debug, Clone)]
pub(crate) struct AuthServer {
    pub issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    registration_endpoint: Option<String>,
    revocation_endpoint: Option<String>,
    token_endpoint_auth_methods: Vec<String>,
    iss_parameter_supported: bool,
    /// Takes a client ID metadata document URL as the `client_id`.
    client_metadata_documents: bool,
}

/// Where and how to sign in to one MCP server.
#[derive(Debug, Clone)]
pub(crate) struct Discovered {
    /// The resource tokens are asked for (RFC 8707).
    pub resource: String,
    scopes_supported: Vec<String>,
    pub server: AuthServer,
}

/// The client a sign-in uses.
#[derive(Debug, Clone)]
struct ClientCredentials {
    client_id: String,
    client_secret: Option<String>,
    auth_method: String,
}

/// A sign-in waiting for the browser to come back.
#[derive(Debug, Clone)]
pub(crate) struct PendingSignIn {
    pub server: String,
    pub url: String,
    pub redirect_uri: String,
    pub state: String,
    verifier: String,
    discovered: Discovered,
    client: ClientCredentials,
    scopes: Vec<String>,
}

/// Finds the authorization server of the MCP server at `url`: its protected resource metadata
/// at the path-aware well-known address, then the root one, then the one a 401 points to.
pub(crate) async fn discover(http: &reqwest::Client, url: &str) -> OAuthResult<Discovered> {
    let server_url = Url::parse(url).map_err(|err| OAuthError::Other(err.into()))?;
    let mut metadata = None;
    for candidate in resource_metadata_urls(&server_url) {
        if let Some(found) = fetch_json(http, &candidate).await? {
            metadata = Some(found);
            break;
        }
    }
    if metadata.is_none() {
        if let Some(pointer) = challenge_metadata_url(http, url).await? {
            metadata = fetch_json(http, &pointer).await?;
        }
    }
    let Some(metadata) = metadata else {
        return Err(OAuthError::Refused(format!(
            "{url} does not say where to sign in (no OAuth protected resource metadata)"
        )));
    };
    let resource = metadata
        .get("resource")
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_owned();
    if !covers(&resource, &server_url) {
        return Err(OAuthError::Refused(format!(
            "the sign-in metadata of {url} is for another server ({resource})"
        )));
    }
    let issuer = metadata
        .get("authorization_servers")
        .and_then(Value::as_array)
        .and_then(|servers| servers.iter().find_map(Value::as_str))
        .ok_or_else(|| {
            OAuthError::Refused(format!(
                "{url} names no authorization server to sign in with"
            ))
        })?;
    let server = authorization_server(http, issuer).await?;
    Ok(Discovered {
        resource,
        scopes_supported: strings(metadata.get("scopes_supported")),
        server,
    })
}

/// Starts a sign-in: picks or registers a client and builds the URL the operator opens.
pub(crate) async fn begin(
    http: &reqwest::Client,
    server: &str,
    url: &str,
    wanted_scopes: &[String],
    clients: &HashMap<String, McpOAuthClient>,
    redirect_uri: &str,
) -> OAuthResult<(PendingSignIn, String)> {
    check_loopback_redirect(redirect_uri)?;
    let discovered = discover(http, url).await?;
    let scopes = if wanted_scopes.is_empty() {
        discovered.scopes_supported.clone()
    } else {
        wanted_scopes.to_vec()
    };
    let client = match clients.get(&discovered.server.issuer) {
        Some(client) => pre_registered(client, &discovered.server),
        None if discovered.server.client_metadata_documents => ClientCredentials {
            client_id: CLIENT_METADATA_URL.to_owned(),
            client_secret: None,
            auth_method: "none".to_owned(),
        },
        None => register(http, &discovered.server, redirect_uri, &scopes).await?,
    };
    let (verifier, challenge) = generate_pkce();
    let state = random_state();
    let mut auth_url = Url::parse(&discovered.server.authorization_endpoint)
        .map_err(|err| OAuthError::Other(err.into()))?;
    {
        let mut query = auth_url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &client.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", &discovered.resource);
        if !scopes.is_empty() {
            query.append_pair("scope", &scopes.join(" "));
        }
        if discovered.server.issuer == GOOGLE_ISSUER {
            // Google hands out a refresh token only for offline access, and again only on consent.
            query
                .append_pair("access_type", "offline")
                .append_pair("prompt", "consent");
        } else if scopes.iter().any(|scope| scope == "offline_access") {
            // OpenID Connect ignores offline_access unless the operator is asked to consent.
            query.append_pair("prompt", "consent");
        }
    }
    let pending = PendingSignIn {
        server: server.to_owned(),
        url: url.to_owned(),
        redirect_uri: redirect_uri.to_owned(),
        state,
        verifier,
        discovered,
        client,
        scopes,
    };
    Ok((pending, auth_url.into()))
}

/// Finishes a sign-in with the URL the browser was sent back to.
pub(crate) async fn finish(
    http: &reqwest::Client,
    pending: &PendingSignIn,
    redirect_url: &str,
    now: i64,
) -> OAuthResult<McpOAuthGrant> {
    let answer = Url::parse(redirect_url.trim())
        .map_err(|_| OAuthError::Refused("the sign-in answer is not a URL".into()))?;
    let expected =
        Url::parse(&pending.redirect_uri).map_err(|err| OAuthError::Other(err.into()))?;
    if answer.scheme() != expected.scheme()
        || answer.host_str() != expected.host_str()
        || answer.port_or_known_default() != expected.port_or_known_default()
        || answer.path() != expected.path()
    {
        return Err(OAuthError::Refused(
            "the sign-in answer came back to another address".into(),
        ));
    }
    let params: HashMap<String, String> = answer.query_pairs().into_owned().collect();
    if params.get("state") != Some(&pending.state) {
        return Err(OAuthError::Refused(
            "the sign-in answer belongs to another sign-in".into(),
        ));
    }
    let issuer = &pending.discovered.server;
    match params.get("iss") {
        Some(iss) if normalize_issuer(iss) != issuer.issuer => {
            return Err(OAuthError::Refused(format!(
                "the sign-in answer came from {iss}, not {}",
                issuer.issuer
            )));
        }
        None if issuer.iss_parameter_supported => {
            return Err(OAuthError::Refused(format!(
                "the sign-in answer does not say it came from {}",
                issuer.issuer
            )));
        }
        _ => {}
    }
    if let Some(error) = params.get("error") {
        let detail = params
            .get("error_description")
            .map_or_else(|| error.clone(), |text| format!("{error}: {text}"));
        return Err(OAuthError::Refused(format!(
            "the sign-in was refused ({detail})"
        )));
    }
    let code = params
        .get("code")
        .ok_or_else(|| OAuthError::Refused("the sign-in answer has no code".into()))?;
    let grant = McpOAuthGrant {
        url: pending.url.clone(),
        issuer: issuer.issuer.clone(),
        resource: pending.discovered.resource.clone(),
        client_id: pending.client.client_id.clone(),
        client_secret: pending.client.client_secret.clone(),
        token_endpoint_auth_method: pending.client.auth_method.clone(),
        token_endpoint: issuer.token_endpoint.clone(),
        revocation_endpoint: issuer.revocation_endpoint.clone(),
        scopes: pending.scopes.clone(),
        ..McpOAuthGrant::default()
    };
    let form = vec![
        ("grant_type", "authorization_code".to_owned()),
        ("code", code.clone()),
        ("redirect_uri", pending.redirect_uri.clone()),
        ("code_verifier", pending.verifier.clone()),
        ("resource", grant.resource.clone()),
    ];
    let tokens = token_request(http, &grant, form).await?;
    Ok(apply_tokens(grant, tokens, now))
}

/// Why a refresh failed.
#[derive(Debug)]
pub(crate) enum RefreshError {
    /// Only signing in again helps.
    SignInRequired(String),
    /// Try again later.
    Other(anyhow::Error),
}

/// A new access token for `grant`.
pub(crate) async fn refresh(
    http: &reqwest::Client,
    grant: &McpOAuthGrant,
    now: i64,
) -> Result<McpOAuthGrant, RefreshError> {
    let Some(refresh_token) = grant.refresh_token.clone() else {
        return Err(RefreshError::SignInRequired(
            "the sign-in expired and the server gave no way to renew it".into(),
        ));
    };
    let form = vec![
        ("grant_type", "refresh_token".to_owned()),
        ("refresh_token", refresh_token),
        ("resource", grant.resource.clone()),
    ];
    match token_request(http, grant, form).await {
        Ok(tokens) => Ok(apply_tokens(grant.clone(), tokens, now)),
        Err(OAuthError::Refused(message)) => Err(RefreshError::SignInRequired(message)),
        Err(OAuthError::ClientRequired { issuer }) => Err(RefreshError::SignInRequired(format!(
            "{issuer} no longer knows RushDino's client"
        ))),
        Err(OAuthError::Other(err)) => Err(RefreshError::Other(err)),
    }
}

/// Asks the authorization server to forget `grant` (RFC 7009). Best effort: the grant is
/// deleted from RushDino either way.
pub(crate) async fn revoke(http: &reqwest::Client, grant: &McpOAuthGrant) -> anyhow::Result<()> {
    let Some(endpoint) = grant.revocation_endpoint.as_deref() else {
        return Ok(());
    };
    let (token, hint) = match grant.refresh_token.as_deref() {
        Some(token) => (token, "refresh_token"),
        None => (grant.access_token.as_str(), "access_token"),
    };
    let mut form = vec![
        ("token", token.to_owned()),
        ("token_type_hint", hint.to_owned()),
    ];
    let request = client_authenticated(http.post(endpoint), grant, &mut form);
    let response = tokio::time::timeout(TOKEN_TIMEOUT, request.form(&form).send())
        .await
        .map_err(|_| anyhow::anyhow!("revocation timed out"))??;
    if !response.status().is_success() {
        anyhow::bail!("revocation answered HTTP {}", response.status());
    }
    Ok(())
}

/// Whether the grant's access token is still good at `now`.
pub(crate) fn fresh(grant: &McpOAuthGrant, now: i64) -> bool {
    grant
        .expires_at
        .is_none_or(|expires_at| now + EXPIRY_MARGIN_SECS < expires_at)
}

fn resource_metadata_urls(server_url: &Url) -> Vec<String> {
    let origin = origin_of(server_url);
    let path = server_url.path().trim_end_matches('/');
    let mut urls = Vec::new();
    if !path.is_empty() {
        urls.push(format!(
            "{origin}/.well-known/oauth-protected-resource{path}"
        ));
    }
    urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    urls
}

/// The protected resource metadata URL a 401 from the server points to.
async fn challenge_metadata_url(http: &reqwest::Client, url: &str) -> OAuthResult<Option<String>> {
    let probe = json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} });
    let response = tokio::time::timeout(
        METADATA_TIMEOUT,
        http.post(url)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&probe)
            .send(),
    )
    .await
    .map_err(|_| OAuthError::Other(anyhow::anyhow!("{url} did not answer")))??;
    if response.status() != StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    Ok(response
        .headers()
        .get_all(header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|value| challenge_param(value, "resource_metadata")))
}

/// A parameter of a `WWW-Authenticate: Bearer` challenge.
pub(super) fn challenge_param(challenge: &str, name: &str) -> Option<String> {
    let rest = challenge.trim_start();
    let rest = rest
        .get(..6)
        .filter(|scheme| scheme.eq_ignore_ascii_case("bearer"))
        .map(|_| &rest[6..])?;
    let mut rest = rest.trim_start();
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let key = key.trim().trim_start_matches(',').trim();
        let after = after.trim_start();
        let (value, remainder) = if let Some(quoted) = after.strip_prefix('"') {
            let mut value = String::new();
            let mut chars = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((index, ch)) = chars.next() {
                match ch {
                    '\\' => {
                        if let Some((_, escaped)) = chars.next() {
                            value.push(escaped);
                        }
                    }
                    '"' => {
                        end = index + 1;
                        break;
                    }
                    other => value.push(other),
                }
            }
            (value, &quoted[end.min(quoted.len())..])
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(value);
        }
        rest = remainder.trim_start().trim_start_matches(',').trim_start();
    }
    None
}

/// The metadata of the authorization server `issuer`, checked to be its own.
async fn authorization_server(http: &reqwest::Client, issuer: &str) -> OAuthResult<AuthServer> {
    let issuer = normalize_issuer(issuer);
    let issuer_url = Url::parse(&issuer).map_err(|err| OAuthError::Other(err.into()))?;
    require_secure(&issuer_url, "authorization server")?;
    let origin = origin_of(&issuer_url);
    let path = issuer_url.path().trim_end_matches('/');
    let candidates = if path.is_empty() {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server"),
            format!("{origin}/.well-known/openid-configuration"),
        ]
    } else {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server{path}"),
            format!("{origin}/.well-known/openid-configuration{path}"),
            format!("{origin}{path}/.well-known/openid-configuration"),
        ]
    };
    let mut metadata = None;
    for candidate in candidates {
        if let Some(found) = fetch_json(http, &candidate).await? {
            metadata = Some(found);
            break;
        }
    }
    let metadata = metadata.ok_or_else(|| {
        OAuthError::Refused(format!(
            "{issuer} publishes no authorization server metadata"
        ))
    })?;
    let stated = metadata.get("issuer").and_then(Value::as_str).unwrap_or("");
    if normalize_issuer(stated) != issuer {
        return Err(OAuthError::Refused(format!(
            "the metadata of {issuer} names another issuer ({stated})"
        )));
    }
    if !strings(metadata.get("code_challenge_methods_supported"))
        .iter()
        .any(|method| method == "S256")
    {
        return Err(OAuthError::Refused(format!(
            "{issuer} does not support PKCE (S256), which MCP sign-in requires"
        )));
    }
    let endpoint = |key: &str| -> OAuthResult<Option<String>> {
        let Some(value) = metadata.get(key).and_then(Value::as_str) else {
            return Ok(None);
        };
        let parsed = Url::parse(value).map_err(|err| OAuthError::Other(err.into()))?;
        require_secure(&parsed, key)?;
        Ok(Some(value.to_owned()))
    };
    let required = |key: &str| -> OAuthResult<String> {
        endpoint(key)?
            .ok_or_else(|| OAuthError::Refused(format!("the metadata of {issuer} has no {key}")))
    };
    Ok(AuthServer {
        authorization_endpoint: required("authorization_endpoint")?,
        token_endpoint: required("token_endpoint")?,
        registration_endpoint: endpoint("registration_endpoint")?,
        revocation_endpoint: endpoint("revocation_endpoint")?,
        token_endpoint_auth_methods: strings(metadata.get("token_endpoint_auth_methods_supported")),
        iss_parameter_supported: metadata
            .get("authorization_response_iss_parameter_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        client_metadata_documents: metadata
            .get("client_id_metadata_document_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        issuer,
    })
}

fn pre_registered(client: &McpOAuthClient, server: &AuthServer) -> ClientCredentials {
    let secret = client
        .client_secret
        .clone()
        .filter(|secret| !secret.trim().is_empty());
    let auth_method = match &secret {
        None => "none",
        Some(_) if server.issuer == GITHUB_ISSUER => "client_secret_post",
        Some(_) if server.token_endpoint_auth_methods.is_empty() => "client_secret_basic",
        Some(_)
            if server
                .token_endpoint_auth_methods
                .iter()
                .any(|method| method == "client_secret_post") =>
        {
            "client_secret_post"
        }
        Some(_) => "client_secret_basic",
    };
    ClientCredentials {
        client_id: client.client_id.trim().to_owned(),
        client_secret: secret,
        auth_method: auth_method.to_owned(),
    }
}

/// How a client registered on the spot authenticates at the token endpoint: as a public client
/// where the server allows that, else with the secret the server hands out (Supabase takes only
/// secrets).
fn registration_auth_method(server: &AuthServer) -> &'static str {
    let supports = |method: &str| {
        server
            .token_endpoint_auth_methods
            .iter()
            .any(|known| known == method)
    };
    if server.token_endpoint_auth_methods.is_empty() || supports("none") {
        "none"
    } else if supports("client_secret_basic") {
        "client_secret_basic"
    } else if supports("client_secret_post") {
        "client_secret_post"
    } else {
        "none"
    }
}

/// Registers RushDino as a native app for this sign-in's redirect address (RFC 7591).
async fn register(
    http: &reqwest::Client,
    server: &AuthServer,
    redirect_uri: &str,
    scopes: &[String],
) -> OAuthResult<ClientCredentials> {
    let Some(endpoint) = server.registration_endpoint.as_deref() else {
        return Err(OAuthError::ClientRequired {
            issuer: server.issuer.clone(),
        });
    };
    let requested = registration_auth_method(server);
    let mut body = json!({
        "client_name": "RushDino",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": requested,
        "application_type": "native",
        "software_id": CLIENT_NAME,
        "software_version": env!("CARGO_PKG_VERSION"),
    });
    if !scopes.is_empty() {
        body["scope"] = Value::String(scopes.join(" "));
    }
    let response = tokio::time::timeout(TOKEN_TIMEOUT, http.post(endpoint).json(&body).send())
        .await
        .map_err(|_| OAuthError::Other(anyhow::anyhow!("client registration timed out")))??;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(OAuthError::Refused(format!(
            "{} refused to register RushDino ({})",
            server.issuer,
            oauth_error_text(&answer, status)
        )));
    }
    let client_id = answer
        .get("client_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| OAuthError::Refused("the client registration has no client_id".into()))?;
    let client_secret = answer
        .get("client_secret")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let auth_method = answer
        .get("token_endpoint_auth_method")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| match (&client_secret, requested) {
            (Some(_), "client_secret_post") => "client_secret_post".to_owned(),
            (Some(_), _) => "client_secret_basic".to_owned(),
            (None, _) => "none".to_owned(),
        });
    Ok(ClientCredentials {
        client_id: client_id.to_owned(),
        client_secret,
        auth_method,
    })
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<Value>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

async fn token_request(
    http: &reqwest::Client,
    grant: &McpOAuthGrant,
    mut form: Vec<(&'static str, String)>,
) -> OAuthResult<TokenResponse> {
    let request = client_authenticated(http.post(&grant.token_endpoint), grant, &mut form)
        .header(header::ACCEPT, "application/json");
    let response = tokio::time::timeout(TOKEN_TIMEOUT, request.form(&form).send())
        .await
        .map_err(|_| OAuthError::Other(anyhow::anyhow!("the token request timed out")))??;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    // GitHub answers a refused token request with 200 and an `error`.
    let refused_with_ok = status.is_success() && body.get("error").is_some_and(Value::is_string);
    if refused_with_ok {
        let text = oauth_error_text(&body, status);
        return Err(OAuthError::Refused(format!(
            "{} refused the token request ({text})",
            grant.issuer
        )));
    }
    if !status.is_success() {
        let text = oauth_error_text(&body, status);
        return Err(if status.is_client_error() {
            OAuthError::Refused(format!(
                "{} refused the token request ({text})",
                grant.issuer
            ))
        } else {
            OAuthError::Other(anyhow::anyhow!("the token request failed ({text})"))
        });
    }
    let tokens: TokenResponse = serde_json::from_value(body)
        .map_err(|err| OAuthError::Other(anyhow::anyhow!("unusable token response: {err}")))?;
    if tokens
        .token_type
        .as_deref()
        .is_some_and(|kind| !kind.eq_ignore_ascii_case("bearer"))
    {
        return Err(OAuthError::Refused(
            "the server issued a token RushDino cannot use (not a bearer token)".into(),
        ));
    }
    Ok(tokens)
}

/// Adds the client's credentials to a token-endpoint request.
fn client_authenticated(
    request: reqwest::RequestBuilder,
    grant: &McpOAuthGrant,
    form: &mut Vec<(&'static str, String)>,
) -> reqwest::RequestBuilder {
    match (
        grant.token_endpoint_auth_method.as_str(),
        grant.client_secret.as_deref(),
    ) {
        ("client_secret_basic", Some(secret)) => {
            let encode = |value: &str| {
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
            };
            request.basic_auth(encode(&grant.client_id), Some(encode(secret)))
        }
        ("client_secret_post", Some(secret)) => {
            form.push(("client_id", grant.client_id.clone()));
            form.push(("client_secret", secret.to_owned()));
            request
        }
        _ => {
            form.push(("client_id", grant.client_id.clone()));
            request
        }
    }
}

fn apply_tokens(mut grant: McpOAuthGrant, tokens: TokenResponse, now: i64) -> McpOAuthGrant {
    grant.access_token = tokens.access_token;
    if tokens.refresh_token.is_some() {
        grant.refresh_token = tokens.refresh_token;
    }
    grant.expires_at = tokens
        .expires_in
        .as_ref()
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .map(|seconds| now + seconds);
    if let Some(scope) = tokens.scope {
        grant.scopes = scope.split_whitespace().map(str::to_owned).collect();
    }
    grant
}

fn oauth_error_text(body: &Value, status: StatusCode) -> String {
    match (
        body.get("error").and_then(Value::as_str),
        body.get("error_description").and_then(Value::as_str),
    ) {
        (Some(error), Some(description)) => format!("{error}: {description}"),
        (Some(error), None) => error.to_owned(),
        _ => format!("HTTP {status}"),
    }
}

/// The JSON at `url`, or `None` when nothing is published there.
async fn fetch_json(http: &reqwest::Client, url: &str) -> OAuthResult<Option<Value>> {
    let response = tokio::time::timeout(
        METADATA_TIMEOUT,
        http.get(url)
            .header(header::ACCEPT, "application/json")
            .send(),
    )
    .await
    .map_err(|_| OAuthError::Other(anyhow::anyhow!("{url} did not answer")))??;
    if !response.status().is_success() {
        return Ok(None);
    }
    Ok(response.json::<Value>().await.ok().filter(Value::is_object))
}

/// `https://accounts.google.com/` and `https://accounts.google.com` name one issuer.
pub(super) fn normalize_issuer(issuer: &str) -> String {
    let trimmed = issuer.trim();
    match Url::parse(trimmed) {
        Ok(url) if url.path() == "/" && url.query().is_none() => origin_of(&url),
        _ => trimmed.trim_end_matches('/').to_owned(),
    }
}

/// Whether protected resource `resource` covers the server at `server_url`: same origin, and
/// the server's path inside the resource's.
fn covers(resource: &str, server_url: &Url) -> bool {
    let Ok(resource) = Url::parse(resource) else {
        return false;
    };
    if origin_of(&resource) != origin_of(server_url) {
        return false;
    }
    let base = resource.path().trim_end_matches('/');
    let path = server_url.path().trim_end_matches('/');
    path == base || path.starts_with(&format!("{base}/"))
}

fn origin_of(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// Tokens go only over HTTPS, or plain HTTP to this computer.
pub(crate) fn require_secure(url: &Url, what: &str) -> OAuthResult<()> {
    if url.scheme() == "https" || (url.scheme() == "http" && is_loopback(url)) {
        Ok(())
    } else {
        Err(OAuthError::Refused(format!(
            "the {what} must use HTTPS ({url})"
        )))
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The browser may come back only to a loopback address (RFC 8252 §7.3).
fn check_loopback_redirect(redirect_uri: &str) -> OAuthResult<()> {
    let url = Url::parse(redirect_uri)
        .map_err(|_| OAuthError::Refused("the sign-in return address is not a URL".into()))?;
    if url.scheme() != "http" || !is_loopback(&url) || url.fragment().is_some() {
        return Err(OAuthError::Refused(
            "the sign-in return address must be http://127.0.0.1 or http://localhost".into(),
        ));
    }
    Ok(())
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod tests;
