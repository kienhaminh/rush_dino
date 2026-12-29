// cargo hakari's workspace-hack only unifies dependency features; naming it here
// keeps Cargo's unused_dependencies lint from flagging it.
use rushdino_workspace_hack as _;

pub use rushdino_catalog::plugins;
pub use rushdino_catalog::prompt;
#[doc(hidden)]
pub use rushdino_catalog::prompt as chat_prompt;
pub use rushdino_client_rpc::connect_code;

pub mod asset_sync;
pub mod bot_identity;
pub mod bot_service_identity;
pub mod config;
pub mod db;
pub mod digest;
pub mod error;
pub mod fs_atomic;
pub mod init;
pub mod models;
pub mod pricing;
pub mod provider_failure;
pub mod rich_content;
pub mod run_checkpoints;
pub mod sandbox_grants;
pub mod security_log;
pub mod server_lifetime;
pub mod service_usage;
pub mod skill_format;
pub mod skills;
pub mod templates;
#[cfg(feature = "test-support")]
pub mod test_db;
pub mod text;
pub mod time;
pub mod timing;
pub mod updates;
pub mod user_notifications;
#[cfg(windows)]
pub(crate) mod windows_permissions;

pub use config::{AppConfig, CredentialsConfig, McpServerConfig, Provider};
pub use error::{AppError, HaltReason, RefusalKind, Result};
pub use provider_failure::{ProviderErrorKind, ProviderFailure};
pub use rich_content::{LinkTarget, RichContent, RichContentBlock, TextFormat};
