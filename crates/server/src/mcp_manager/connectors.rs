//! Connectors: the operator's MCP servers as Settings › Connectors (ready-made ones) and
//! Settings › MCP servers (added by address) manage them. Adding,
//! changing and removing one, the OAuth client of an authorization server, and signing in and
//! out. Servers live in `config.toml` (`mcp_servers`), sign-ins in `credentials.toml`.

use std::sync::Arc;

use rushdino_common::{
    config::{McpOAuthClient, McpOAuthGrant},
    AppError, McpServerConfig, RefusalKind, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::{
    mcp_manager::{
        oauth::{self, OAuthError},
        McpServerStatus, SIGN_IN_TTL,
    },
    state::AppState,
};

const MAX_NAME_LEN: usize = 40;
const GOOGLE_ISSUER: &str = "https://accounts.google.com";
/// Makes a Google Cloud project with the Workspace MCP APIs on and a "Desktop app" OAuth
/// client, in Google's personal (single-account) mode.
const GOOGLE_CLIENT_SETUP_URL: &str = "https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true";
const GMAIL_SCOPE: &str = "https://www.googleapis.com/auth/gmail.";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.";
pub(crate) const GITHUB_ISSUER: &str = "https://github.com/login/oauth";
/// What Railway's MCP server asks for, plus a refresh token so a sign-in outlasts the hour.
const RAILWAY_SCOPES: [&str; 4] = [
    "workspace:member",
    "support:read",
    "support:write",
    "offline_access",
];
/// Every Supabase scope that only reads.
const SUPABASE_READ_SCOPES: [&str; 8] = [
    "organizations:read",
    "projects:read",
    "database:read",
    "analytics:read",
    "secrets:read",
    "edge_functions:read",
    "environment:read",
    "storage:read",
];

/// A connector the desktop offers ready-made.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub scopes: Vec<String>,
    /// Where the operator makes the OAuth client this connector needs, when its
    /// authorization server registers none itself.
    pub client_setup: Option<ClientSetup>,
    /// Reached as the GitHub account signed in on the server's machine: nothing to sign in to
    /// or register here.
    pub github_account: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ClientSetup {
    pub issuer: &'static str,
    pub url: &'static str,
    /// Whether the operator already added a client for `issuer`.
    pub client_saved: bool,
}

pub(crate) fn presets(state: &AppState) -> Result<Vec<Preset>> {
    let credentials = state.config_store().load_credentials_cached()?;
    let google = || {
        Some(ClientSetup {
            issuer: GOOGLE_ISSUER,
            url: GOOGLE_CLIENT_SETUP_URL,
            client_saved: credentials.mcp_oauth_clients.contains_key(GOOGLE_ISSUER),
        })
    };
    let gmail = |scopes: &[&str]| scopes.iter().map(|s| format!("{GMAIL_SCOPE}{s}")).collect();
    Ok(vec![
        Preset {
            id: "gmail",
            label: "Gmail",
            description: "Read, search, label and draft mail.",
            name: "gmail",
            url: "https://gmailmcp.googleapis.com/mcp/v1",
            scopes: gmail(&["readonly", "compose", "modify", "settings.basic"]),
            client_setup: google(),
            github_account: false,
        },
        Preset {
            id: "gmail_readonly",
            label: "Gmail (read only)",
            description: "Read and search mail; nothing can be changed or sent.",
            name: "gmail",
            url: "https://gmailmcp.googleapis.com/mcp/v1",
            scopes: gmail(&["readonly"]),
            client_setup: google(),
            github_account: false,
        },
        Preset {
            id: "drive",
            label: "Google Drive",
            description: "Read files; edit the ones it made.",
            name: "drive",
            url: "https://drivemcp.googleapis.com/mcp/v1",
            scopes: ["readonly", "file"]
                .iter()
                .map(|s| format!("{DRIVE_SCOPE}{s}"))
                .collect(),
            client_setup: google(),
            github_account: false,
        },
        Preset {
            id: "github",
            label: "GitHub",
            description: "Work with repos, issues and PRs.",
            name: "github",
            url: "https://api.githubcopilot.com/mcp/",
            scopes: Vec::new(),
            client_setup: None,
            github_account: true,
        },
        Preset {
            id: "github_readonly",
            label: "GitHub (read only)",
            description: "Read repos, issues and PRs; nothing can be changed.",
            name: "github",
            url: "https://api.githubcopilot.com/mcp/readonly",
            scopes: Vec::new(),
            client_setup: None,
            github_account: true,
        },
        Preset {
            id: "railway",
            label: "Railway",
            description: "Deploy services; read their logs.",
            name: "railway",
            url: "https://mcp.railway.com",
            scopes: owned(&RAILWAY_SCOPES),
            client_setup: None,
            github_account: false,
        },
        Preset {
            id: "vercel",
            label: "Vercel",
            description: "Manage deployments; read logs.",
            name: "vercel",
            url: "https://mcp.vercel.com",
            scopes: owned(&["openid", "offline_access"]),
            client_setup: None,
            github_account: false,
        },
        Preset {
            id: "supabase",
            label: "Supabase",
            description: "Manage projects and run SQL.",
            name: "supabase",
            url: "https://mcp.supabase.com/mcp",
            // The server's own list, every scope it has.
            scopes: Vec::new(),
            client_setup: None,
            github_account: false,
        },
        Preset {
            id: "supabase_readonly",
            label: "Supabase (read only)",
            description: "Read projects, tables and logs; nothing can be changed.",
            name: "supabase",
            url: "https://mcp.supabase.com/mcp?read_only=true",
            scopes: owned(&SUPABASE_READ_SCOPES),
            client_setup: None,
            github_account: false,
        },
    ])
}

fn owned(scopes: &[&str]) -> Vec<String> {
    scopes.iter().map(|scope| (*scope).to_owned()).collect()
}

/// A new connector.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewConnector {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub auth_header: Option<String>,
    #[serde(default)]
    pub oauth: bool,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Reach it as the GitHub account signed in on the server's machine (GitHub's own MCP
    /// server only).
    #[serde(default)]
    pub github_account: bool,
}

/// Changes to a connector; absent fields stay.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectorPatch {
    #[serde(default)]
    pub url: Option<String>,
    /// `null` removes the header.
    #[serde(default, deserialize_with = "double_option")]
    #[schemars(with = "Option<String>")]
    pub auth_header: Option<Option<String>>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
}

fn double_option<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

pub(crate) async fn add(state: &AppState, input: NewConnector) -> Result<McpServerStatus> {
    let name = valid_name(&input.name)?;
    let url = valid_url(&input.url, input.oauth)?;
    let config = McpServerConfig {
        name: name.clone(),
        url,
        auth_header: clean_header(input.auth_header),
        oauth: input.oauth,
        scopes: valid_scopes(input.scopes)?,
        github_account: input.github_account,
    };
    if config.oauth && config.auth_header.is_some() {
        return Err(invalid(
            "connector_auth_conflict",
            "a connector signs in with OAuth or sends a fixed header, not both",
        ));
    }
    if config.github_account {
        if config.oauth || config.auth_header.is_some() {
            return Err(invalid(
                "connector_auth_conflict",
                "a connector that uses this machine's GitHub account needs no other sign-in",
            ));
        }
        github_only(&config.url)?;
    }
    save_servers(state, |servers| {
        if servers.iter().any(|server| server.name == name) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "connector_exists",
                message: format!("a connector named '{name}' already exists"),
            });
        }
        servers.push(config);
        Ok(())
    })
    .await?;
    status_of(state, &name)
}

pub(crate) async fn update(
    state: &AppState,
    name: &str,
    patch: ConnectorPatch,
) -> Result<McpServerStatus> {
    save_servers(state, |servers| {
        let server = find_mut(servers, name)?;
        if let Some(url) = patch.url {
            server.url = valid_url(&url, server.oauth)?;
            if server.github_account {
                github_only(&server.url)?;
            }
        }
        if let Some(header) = patch.auth_header {
            server.auth_header = clean_header(header);
            if (server.oauth || server.github_account) && server.auth_header.is_some() {
                return Err(invalid(
                    "connector_auth_conflict",
                    "a connector signs in with OAuth or sends a fixed header, not both",
                ));
            }
        }
        if let Some(scopes) = patch.scopes {
            server.scopes = valid_scopes(scopes)?;
        }
        Ok(())
    })
    .await?;
    status_of(state, name)
}

/// Removes a connector and its sign-in, which the authorization server is asked to revoke.
pub(crate) async fn remove(state: &AppState, name: &str) -> Result<()> {
    save_servers(state, |servers| {
        find_mut(servers, name)?;
        servers.retain(|server| server.name != name);
        Ok(())
    })
    .await?;
    if let Some(grant) = take_grant(state, name).await? {
        revoke_in_background(state, name, grant);
    }
    state.mcp_manager.forget_pins(name).await;
    Ok(())
}

/// The operator has looked at the tools of connector `name` that changed (see
/// `crate::mcp_manager::McpServerStatus::tools_changed`).
pub(crate) async fn mark_tools_reviewed(state: &AppState, name: &str) -> Result<McpServerStatus> {
    status_of(state, name)?;
    state.mcp_manager.mark_tools_reviewed(name).await?;
    status_of(state, name)
}

/// The OAuth client the operator registered at a connector's authorization server.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientInput {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    /// A client file as Google Cloud downloads it (`{"installed": {...}}`).
    #[serde(default)]
    pub client_json: Option<String>,
}

/// Saves the client for the authorization server of connector `name`; returns its issuer.
pub(crate) async fn set_client(state: &AppState, name: &str, input: ClientInput) -> Result<String> {
    let client = client_from_input(input)?;
    let config = server_config(state, name)?;
    if !config.oauth {
        return Err(invalid(
            "connector_not_oauth",
            "this connector does not sign in with OAuth",
        ));
    }
    let discovered = oauth::discover(state.mcp_manager.http(), &config.url)
        .await
        .map_err(oauth_failure)?;
    let issuer = discovered.server.issuer;
    let guard = state.config_store().lock_write().await?;
    let mut credentials = guard.load_credentials()?;
    credentials.mcp_oauth_clients.insert(issuer.clone(), client);
    guard.save_credentials(&credentials)?;
    drop(guard);
    state.runtime.update_redactor(&credentials);
    Ok(issuer)
}

fn client_from_input(input: ClientInput) -> Result<McpOAuthClient> {
    let (client_id, client_secret) = match input.client_json {
        Some(raw) => {
            let file: Value = serde_json::from_str(raw.trim())
                .map_err(|_| invalid("invalid_client_file", "the client file is not JSON"))?;
            let section = file
                .get("installed")
                .or_else(|| file.get("web"))
                .unwrap_or(&file);
            let text = |key: &str| section.get(key).and_then(Value::as_str).map(str::to_owned);
            (text("client_id"), text("client_secret"))
        }
        None => (input.client_id, input.client_secret),
    };
    let client_id = client_id
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty() && id.len() <= 512 && !id.contains(char::is_whitespace))
        .ok_or_else(|| invalid("invalid_client", "a client ID is required"))?;
    let client_secret = client_secret
        .map(|secret| secret.trim().to_owned())
        .filter(|secret| !secret.is_empty());
    Ok(McpOAuthClient {
        client_id,
        client_secret,
    })
}

#[derive(Debug, Serialize)]
pub(crate) struct SignInStarted {
    pub session_id: String,
    pub auth_url: String,
    pub expires_in_secs: u64,
}

/// Starts signing in to connector `name`; the browser comes back to `redirect_uri`, a
/// loopback address the desktop listens on.
pub(crate) async fn begin_sign_in(
    state: &AppState,
    name: &str,
    redirect_uri: &str,
) -> Result<SignInStarted> {
    let config = server_config(state, name)?;
    if !config.oauth {
        return Err(invalid(
            "connector_not_oauth",
            "this connector does not sign in with OAuth",
        ));
    }
    let credentials = state.config_store().load_credentials_cached()?;
    let (pending, auth_url) = oauth::begin(
        state.mcp_manager.http(),
        name,
        &config.url,
        &config.scopes,
        &credentials.mcp_oauth_clients,
        redirect_uri,
    )
    .await
    .map_err(oauth_failure)?;
    let session_id = uuid::Uuid::new_v4().to_string();
    state
        .mcp_manager
        .sign_ins()
        .insert(session_id.clone(), pending);
    Ok(SignInStarted {
        session_id,
        auth_url,
        expires_in_secs: SIGN_IN_TTL.as_secs(),
    })
}

/// Finishes a sign-in with the URL the browser came back to, saves it and connects.
pub(crate) async fn finish_sign_in(
    state: &AppState,
    name: &str,
    session_id: &str,
    redirect_url: &str,
) -> Result<McpServerStatus> {
    let pending = state
        .mcp_manager
        .sign_ins()
        .take_if_fresh(session_id, SIGN_IN_TTL, std::time::Instant::now())
        .filter(|pending| pending.server == name)
        .ok_or_else(|| AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "sign_in_expired",
            message: "this sign-in expired or was already used: start again".to_owned(),
        })?;
    let grant = oauth::finish(
        state.mcp_manager.http(),
        &pending,
        redirect_url,
        chrono::Utc::now().timestamp(),
    )
    .await
    .map_err(oauth_failure)?;
    let guard = state.config_store().lock_write().await?;
    let config = guard.load_config()?;
    if !config
        .mcp_servers
        .iter()
        .any(|server| server.name == name && server.url == pending.url && server.oauth)
    {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "connector_changed",
            message: "the connector changed while you signed in: start again".to_owned(),
        });
    }
    let mut credentials = guard.load_credentials()?;
    let previous = credentials.mcp_oauth.insert(name.to_owned(), grant);
    guard.save_credentials(&credentials)?;
    drop(guard);
    state.runtime.update_redactor(&credentials);
    if let Some(previous) = previous {
        revoke_in_background(state, name, previous);
    }
    state.mcp_manager.restart(name);
    status_of(state, name)
}

/// Signs out of connector `name`: deletes the sign-in and asks the server to revoke it.
pub(crate) async fn sign_out(state: &AppState, name: &str) -> Result<McpServerStatus> {
    if server_config(state, name)?.github_account {
        return Err(invalid(
            "connector_github_account",
            "this connector uses the GitHub account signed in on the server's machine; \
             remove the connector, or sign out there with `gh auth logout`",
        ));
    }
    if let Some(grant) = take_grant(state, name).await? {
        revoke_in_background(state, name, grant);
    }
    state
        .mcp_manager
        .sign_out(name, format!("sign in to '{name}' to use it"));
    status_of(state, name)
}

async fn take_grant(state: &AppState, name: &str) -> Result<Option<McpOAuthGrant>> {
    let guard = state.config_store().lock_write().await?;
    let mut credentials = guard.load_credentials()?;
    let grant = credentials.mcp_oauth.remove(name);
    if grant.is_some() {
        guard.save_credentials(&credentials)?;
    }
    Ok(grant)
}

fn revoke_in_background(state: &AppState, name: &str, grant: McpOAuthGrant) {
    let http = state.mcp_manager.http().clone();
    let name = name.to_owned();
    tokio::spawn(async move {
        if let Err(err) = oauth::revoke(&http, &grant).await {
            tracing::warn!(server = %name, error = %err, "mcp: could not revoke a sign-in");
        }
    });
}

/// Applies `change` to the configured servers, saves them and reconnects what changed.
async fn save_servers(
    state: &AppState,
    change: impl FnOnce(&mut Vec<McpServerConfig>) -> Result<()>,
) -> Result<()> {
    let guard = state.config_store().lock_write().await?;
    let mut config = guard.load_config()?;
    change(&mut config.mcp_servers)?;
    guard.save_config(&config)?;
    let servers = config.mcp_servers.clone();
    state.runtime.update_config(Arc::new(config));
    drop(guard);
    match state.engine_opt() {
        Some(engine) => state
            .mcp_manager
            .reconcile_and_register(&servers, engine.tool_registry.clone()),
        None => state.mcp_manager.reconcile(&servers),
    }
    Ok(())
}

fn server_config(state: &AppState, name: &str) -> Result<McpServerConfig> {
    state
        .config_store()
        .load_config()?
        .mcp_servers
        .into_iter()
        .find(|server| server.name == name)
        .ok_or_else(|| AppError::NotFound(format!("connector '{name}'")))
}

fn find_mut<'a>(servers: &'a mut [McpServerConfig], name: &str) -> Result<&'a mut McpServerConfig> {
    servers
        .iter_mut()
        .find(|server| server.name == name)
        .ok_or_else(|| AppError::NotFound(format!("connector '{name}'")))
}

fn status_of(state: &AppState, name: &str) -> Result<McpServerStatus> {
    state
        .mcp_manager
        .status_snapshot()
        .into_iter()
        .find(|status| status.name == name)
        .ok_or_else(|| AppError::NotFound(format!("connector '{name}'")))
}

fn valid_name(name: &str) -> Result<String> {
    let name = name.trim();
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && !name.contains("__");
    if ok {
        Ok(name.to_owned())
    } else {
        Err(invalid(
            "invalid_connector_name",
            "a connector name is 1 to 40 lowercase letters, digits, '-' or '_' (no '__')",
        ))
    }
}

fn valid_url(url: &str, oauth: bool) -> Result<String> {
    let url = url.trim();
    let parsed = Url::parse(url).map_err(|_| {
        invalid(
            "invalid_connector_url",
            "the connector address is not a URL",
        )
    })?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        return Err(invalid(
            "invalid_connector_url",
            "the connector address must be an http(s) URL",
        ));
    }
    if oauth && oauth::require_secure(&parsed, "connector").is_err() {
        return Err(invalid(
            "invalid_connector_url",
            "a connector that signs in must use HTTPS",
        ));
    }
    Ok(url.to_owned())
}

/// The machine's GitHub token only ever goes to GitHub's own MCP server.
fn github_only(url: &str) -> Result<()> {
    if crate::github::account::is_github_mcp(url) {
        Ok(())
    } else {
        Err(invalid(
            "connector_not_github",
            "only GitHub's MCP server (https://api.githubcopilot.com) can use this machine's \
             GitHub account",
        ))
    }
}

fn valid_scopes(scopes: Vec<String>) -> Result<Vec<String>> {
    let mut clean: Vec<String> = Vec::new();
    for scope in scopes {
        let scope = scope.trim();
        if scope.is_empty() {
            continue;
        }
        if scope.contains(char::is_whitespace) || scope.len() > 512 {
            return Err(invalid("invalid_scope", "a scope is one word"));
        }
        if !clean.iter().any(|known| known == scope) {
            clean.push(scope.to_owned());
        }
    }
    Ok(clean)
}

fn clean_header(header: Option<String>) -> Option<String> {
    header
        .map(|header| header.trim().to_owned())
        .filter(|header| !header.is_empty())
}

fn invalid(code: &'static str, message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code,
        message: message.to_owned(),
    }
}

fn oauth_failure(err: OAuthError) -> AppError {
    match err {
        OAuthError::ClientRequired { issuer } => AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "oauth_client_required",
            message: format!(
                "{issuer} does not register apps by itself: add your OAuth client for it first"
            ),
        },
        OAuthError::Refused(message) => AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "sign_in_refused",
            message,
        },
        OAuthError::Other(err) => AppError::Provider(format!("{err:#}")),
    }
}

#[cfg(test)]
#[path = "connectors_tests.rs"]
mod tests;
