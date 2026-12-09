//! OAuth secrets of MCP connectors, kept in `credentials.toml`.

use serde::{Deserialize, Serialize};

/// An OAuth client the operator registered with an authorization server themselves (such as a
/// Google Cloud "Desktop app" client), used for every connector that signs in there.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpOAuthClient {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

/// One connector's sign-in: what refreshing and revoking it needs, and the current tokens.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpOAuthGrant {
    /// The server URL signed in to; a connector whose URL changed must sign in again.
    pub url: String,
    pub issuer: String,
    /// RFC 8707 resource the tokens are for.
    pub resource: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// `client_secret_post`, `client_secret_basic` or `none`.
    pub token_endpoint_auth_method: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds when `access_token` expires, if the server said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Scopes the server granted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

impl McpOAuthGrant {
    /// Every secret the grant holds.
    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        [
            Some(self.access_token.as_str()),
            self.refresh_token.as_deref(),
            self.client_secret.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
    }
}
