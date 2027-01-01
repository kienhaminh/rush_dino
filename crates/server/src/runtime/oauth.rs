//! Subscription OAuth PKCE session manager for OpenAI Codex and Anthropic Claude.
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Instant,
};

use crate::auth::PendingOAuthLogin;
use rushdino_common::{
    AppError, Result,
    config::{AuthMethod, Provider as ProviderKind, ProviderProfile},
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use uuid::Uuid;

use crate::{constants::OAUTH_SESSION_TTL, state::ProviderHub};

/// Request payload for `POST /api/oauth` (subscription providers only: `openai` or `anthropic`).
#[derive(Debug, Deserialize)]
pub(crate) struct StartRequest {
    pub provider: String,
    #[serde(default, alias = "profileId")]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Response returned by `POST /api/oauth`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StartResult {
    pub session_id: String,
    pub profile_id: String,
    pub auth_url: String,
    pub callback_listening: bool,
}

/// Response returned by `GET /api/oauth/:id` and `POST /api/oauth/:id`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StatusResult {
    pub session_id: String,
    pub profile_id: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone)]
struct OAuthSession {
    profile: ProviderProfile,
    pending: PendingOAuthLogin,
    status: String,
    message: Option<String>,
    created_at: Instant,
}

/// Manages active subscription OAuth PKCE sign-in sessions in memory with automatic expiry.
#[derive(Default)]
pub struct OAuthManager {
    sessions: RwLock<HashMap<String, OAuthSession>>,
}

impl OAuthManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a subscription OAuth PKCE flow for `openai` or `anthropic`, ensuring a backing
    /// OAuth profile exists and spawning a loopback listener for OpenAI when available.
    pub(crate) async fn start(
        self: &Arc<Self>,
        providers: Arc<ProviderHub>,
        req: StartRequest,
    ) -> Result<StartResult> {
        self.prune_expired();
        let kind = parse_subscription_provider(&req.provider)?;
        let profile = ensure_subscription_profile(
            &providers,
            &kind,
            req.profile_id.as_deref(),
            req.name.as_deref(),
        )?;

        let pending = crate::auth::start(&kind)?;
        let session_id = Uuid::new_v4().to_string();
        let auth_url = pending.auth_url.clone();
        let profile_id = profile.id.clone();

        {
            let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            guard.insert(
                session_id.clone(),
                OAuthSession {
                    profile,
                    pending,
                    status: "waiting".to_owned(),
                    message: None,
                    created_at: Instant::now(),
                },
            );
        }

        let callback_listening = if let Some((port, path)) = crate::auth::local_callback(&kind) {
            spawn_loopback_listener(Arc::clone(self), providers, session_id.clone(), port, path)
                .await
        } else {
            false
        };

        Ok(StartResult {
            session_id,
            profile_id,
            auth_url,
            callback_listening,
        })
    }

    /// Returns the current status of `session_id` (`waiting`, `connected`, `failed`, or `expired`).
    pub(crate) fn status(&self, session_id: &str) -> Result<StatusResult> {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let entry = guard
            .get_mut(session_id)
            .ok_or_else(|| AppError::NotFound(format!("oauth session '{session_id}' not found")))?;
        if entry.status == "waiting" && entry.created_at.elapsed() >= OAUTH_SESSION_TTL {
            entry.status = "expired".to_owned();
            entry.message = Some("Sign-in session expired.".into());
        }
        Ok(StatusResult {
            session_id: session_id.to_owned(),
            profile_id: entry.profile.id.clone(),
            status: entry.status.clone(),
            message: entry.message.clone(),
        })
    }

    /// Completes a pending subscription OAuth session using a pasted redirect URL or code.
    pub(crate) async fn complete(
        &self,
        providers: &ProviderHub,
        session_id: &str,
        redirect_url: &str,
    ) -> Result<StatusResult> {
        let session = {
            let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard.get_mut(session_id).ok_or_else(|| {
                AppError::NotFound(format!("oauth session '{session_id}' not found"))
            })?;
            if entry.status == "connected" {
                return Ok(StatusResult {
                    session_id: session_id.to_owned(),
                    profile_id: entry.profile.id.clone(),
                    status: entry.status.clone(),
                    message: entry.message.clone(),
                });
            }
            if entry.created_at.elapsed() >= OAUTH_SESSION_TTL {
                entry.status = "expired".to_owned();
                entry.message = Some("Sign-in session expired.".into());
                return Err(AppError::Validation("oauth session expired".into()));
            }
            entry.clone()
        };

        let exchange = crate::auth::complete(
            &session.profile,
            &session.pending,
            redirect_url,
            providers.credentials_path(),
        )
        .await
        .and_then(|()| providers.reload_after_oauth(&session.profile.id));

        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        match exchange {
            Ok(()) => {
                if let Some(entry) = guard.get_mut(session_id) {
                    entry.status = "connected".to_owned();
                    entry.message = None;
                }
                Ok(StatusResult {
                    session_id: session_id.to_owned(),
                    profile_id: session.profile.id,
                    status: "connected".to_owned(),
                    message: None,
                })
            }
            Err(err) => {
                if let Some(entry) = guard.get_mut(session_id) {
                    entry.status = "failed".to_owned();
                    entry.message = Some(err.to_string());
                }
                Err(err)
            }
        }
    }

    fn prune_expired(&self) {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, s| s.created_at.elapsed() < OAUTH_SESSION_TTL * 2);
    }
}

fn parse_subscription_provider(raw: &str) -> Result<ProviderKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "openai" => Ok(ProviderKind::OpenAI),
        "anthropic" => Ok(ProviderKind::Anthropic),
        other => Err(AppError::Validation(format!(
            "unsupported subscription OAuth provider '{other}' (expected openai or anthropic)"
        ))),
    }
}

fn ensure_subscription_profile(
    providers: &ProviderHub,
    kind: &ProviderKind,
    profile_id: Option<&str>,
    account_name: Option<&str>,
) -> Result<ProviderProfile> {
    let config = providers.config();
    if let Some(id) = profile_id.map(str::trim).filter(|s| !s.is_empty()) {
        let existing = config
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("profile '{id}' not found")))?;
        if existing.provider_kind != *kind {
            return Err(AppError::Validation(format!(
                "profile '{id}' belongs to a different provider"
            )));
        }
        return Ok(existing);
    }

    let slug = if *kind == ProviderKind::OpenAI {
        "openai"
    } else {
        "anthropic"
    };

    if let Some(name) = account_name.map(str::trim).filter(|s| !s.is_empty()) {
        let base_id = format!("{slug}-{}", slugify(name));
        let mut id = base_id.clone();
        let mut suffix = 2usize;
        while config.profiles.iter().any(|p| p.id == id) {
            id = format!("{base_id}-{suffix}");
            suffix += 1;
        }
        let profile = ProviderProfile {
            id,
            name: name.to_owned(),
            provider_kind: kind.clone(),
            auth_method: AuthMethod::OAuth,
            base_url: None,
        };
        return providers.upsert_profile(profile, None, None);
    }

    if let Some(existing) = config
        .profiles
        .iter()
        .find(|p| p.provider_kind == *kind && p.auth_method == AuthMethod::OAuth)
        .cloned()
    {
        return Ok(existing);
    }

    let profile = ProviderProfile {
        id: slug.to_owned(),
        name: kind.display_name().to_owned(),
        provider_kind: kind.clone(),
        auth_method: AuthMethod::OAuth,
        base_url: None,
    };
    providers.upsert_profile(profile, None, None)
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "account".to_owned()
    } else {
        trimmed.chars().take(32).collect()
    }
}

async fn spawn_loopback_listener(
    manager: Arc<OAuthManager>,
    providers: Arc<ProviderHub>,
    session_id: String,
    port: u16,
    expected_path: String,
) -> bool {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await else {
        return false;
    };
    tokio::spawn(async move {
        let Ok(Ok((mut socket, _))) =
            tokio::time::timeout(OAUTH_SESSION_TTL, listener.accept()).await
        else {
            return;
        };
        let mut buf = [0u8; 4096];
        let Ok(n) = socket.read(&mut buf).await else {
            return;
        };
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or_default();
        if !target.starts_with(&expected_path) {
            return;
        }
        let redirect_url = format!("http://localhost:{port}{target}");
        let body = match manager
            .complete(&providers, &session_id, &redirect_url)
            .await
        {
            Ok(_) => {
                "<html><body><h3>Sign-in complete</h3><p>You can close this tab and return to RushDino.</p></body></html>"
            }
            Err(_) => {
                "<html><body><h3>Sign-in failed</h3><p>Please return to RushDino and try again.</p></body></html>"
            }
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = socket.write_all(response.as_bytes()).await;
    });
    true
}
