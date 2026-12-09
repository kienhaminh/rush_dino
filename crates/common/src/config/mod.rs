mod compaction;
mod credentials;
mod load;
mod lock;
mod mcp_oauth;
mod provider;
mod schema;

pub use credentials::{CredentialsConfig, API_SECRET_ENV, REDACTED_SECRET};
pub use lock::{lock_config, ConfigLock};
pub use mcp_oauth::{McpOAuthClient, McpOAuthGrant};
#[cfg(feature = "test-support")]
pub use provider::is_loopback_url;
pub use provider::{
    is_cli_profile_id, AuthMethod, NewProfile, ProfileSecrets, Provider, ProviderModelConfig,
    ProviderProfile, CLI_PROFILE_PREFIX,
};
pub use schema::*;

pub use compaction::AutoCompactionConfig;
