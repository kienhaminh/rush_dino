mod credentials;
mod load;
mod lock;
mod mcp_oauth;
mod provider;
mod schema;

pub use credentials::{API_SECRET_ENV, CredentialsConfig, REDACTED_SECRET};
pub use lock::{ConfigLock, lock_config};
pub use mcp_oauth::{McpOAuthClient, McpOAuthGrant};
#[cfg(feature = "test-support")]
pub use provider::is_loopback_url;
pub use provider::{
    AuthMethod, CLI_PROFILE_PREFIX, NewProfile, ProfileSecrets, Provider, ProviderProfile,
    is_cli_profile_id,
};
pub use schema::*;
