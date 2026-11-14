pub mod asset_sync;
pub mod cleanup_manifests;
pub mod commands;
pub mod config;
pub mod core_files;
pub mod db;
pub mod digest;
pub mod error;
pub mod init;
pub mod jev;
pub mod models;
pub mod pricing;
pub mod provider_failure;
pub mod release_check;
pub mod rich_content;
pub mod service_usage;
pub mod skill_format;
pub mod skills;
pub mod templates;
#[cfg(feature = "test-support")]
pub mod test_db;
pub mod text;
pub mod time;
pub mod updates;
pub mod user_notifications;
#[cfg(windows)]
pub(crate) mod windows_permissions;

pub use config::{AppConfig, CredentialsConfig, McpServerConfig, Provider};
pub use error::{AppError, HaltReason, RefusalKind, Result};
pub use provider_failure::{ProviderErrorKind, ProviderFailure};
pub use rich_content::{LinkTarget, RichContent, RichContentBlock, TextFormat};
