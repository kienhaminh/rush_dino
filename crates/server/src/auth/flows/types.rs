//! Shared OAuth flow data types.

/// In-progress PKCE login state returned to the caller before browser redirect completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOAuthLogin {
    pub verifier: String,
    pub state: String,
    pub auth_url: String,
}

/// Access/refresh token pair returned by an OAuth token exchange or refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
}
