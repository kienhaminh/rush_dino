//! Provider OAuth PKCE sign-in flows, pluggable credential storage, and cached token refresh.
pub mod cache;
pub mod flows;
pub mod pkce;
pub mod signin;
pub mod store;

pub use cache::{CachedTokenSource, TokenRefresher};
pub use flows::{OAuthTokens, PendingOAuthLogin};
pub use signin::{
    OPENROUTER_TOKEN_URL, complete, complete_openrouter, exchange_subscription, local_callback,
    start, start_openrouter, supports_sign_in,
};
pub use store::{CasOutcome, CredentialStore, FileCredentialStore, StoredTokens};
