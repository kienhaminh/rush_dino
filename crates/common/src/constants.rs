//! Shared backend domain, database, and HTTP API protocol constants.
use std::time::Duration;

pub use crate::models::DESKTOP_CONVERSATION_ID;

/// Current HTTP/SSE API protocol generation served by RushDino.
pub const API_VERSION: u32 = 3;
/// Minimum client API generation accepted by the server.
pub const MIN_CLIENT_API_VERSION: u32 = 1;
/// Current server API capability level advertised on `/api/health`.
pub const API_LEVEL: u32 = 25;

/// Canonical bot ID for the primary assistant.
pub const MAIN_BOT_ID: &str = "main";

/// SQLite pool defaults for file-backed databases.
pub const DB_MAX_CONNECTIONS: u32 = 8;
pub const DB_BUSY_TIMEOUT: Duration = Duration::from_secs(10);
pub const DB_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Security: HMAC request authentication and path validation limits.
pub const MAX_CLOCK_SKEW_SECS: u64 = 60;
pub const NONCE_TTL: Duration = Duration::from_secs(5 * 60);
pub const MAX_NONCES: usize = 16_384;
pub const MAX_DOCUMENT_PATH_LEN: usize = 1024;

/// Shared HTTP header names for request idempotency across server, Desktop, and CLI.
pub const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
pub const IDEMPOTENCY_REPLAYED_HEADER: &str = "idempotency-replayed";
