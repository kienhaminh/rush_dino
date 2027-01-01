pub mod config;
pub mod constants;
pub mod db;
pub mod digest;
pub mod error;
pub mod init;
pub mod models;
pub mod provider_failure;
pub mod rich_content;
pub mod security;
pub mod server_lifetime;
pub mod time;
#[cfg(windows)]
pub(crate) mod windows_permissions;

pub use config::{AppConfig, CredentialsConfig, McpServerConfig, Provider};
pub use error::{AppError, HaltReason, RefusalKind, Result};
pub use provider_failure::{ProviderErrorKind, ProviderFailure};
pub use rich_content::{LinkTarget, RichContent, RichContentBlock, TextFormat};
