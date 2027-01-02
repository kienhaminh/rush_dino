//! Server runtime limits, timeouts, filenames, and shared API protocol constants.
use std::time::Duration;

pub use rushdino_common::constants::{
    API_LEVEL, API_VERSION, DESKTOP_CONVERSATION_ID, IDEMPOTENCY_KEY_HEADER,
    IDEMPOTENCY_REPLAYED_HEADER, MAIN_BOT_ID, MIN_CLIENT_API_VERSION,
};

/// Default SQLite database file inside `~/.rushdino/`.
pub const DB_FILENAME: &str = "sessions.db";
/// Default display name seeded for the primary bot.
pub const DEFAULT_MAIN_NAME: &str = "Dino";
/// Maximum time allowed for graceful Axum shutdown before closing remaining connections.
pub const GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum HTTP request body size verified by the Operator HMAC middleware.
pub const MAX_AUTH_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Retention window for completed HTTP `Idempotency-Key` records (24 hours).
pub const IDEMPOTENCY_TTL_SECS: i64 = 24 * 60 * 60;
/// Maximum time an `in_progress` idempotency lock is held before a crash-abandoned key is reclaimed.
pub const IDEMPOTENCY_STALE_LOCK_SECS: i64 = 60;
/// Maximum allowed length for an `Idempotency-Key` header value.
pub const IDEMPOTENCY_MAX_KEY_LEN: usize = 128;
/// Maximum response body size cached for idempotency replay (1 MiB).
pub const IDEMPOTENCY_MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// Default number of messages returned in a conversation snapshot.
pub const DEFAULT_SNAPSHOT_LIMIT: i64 = 200;
/// Keep-alive interval for conversation SSE streams.
pub const SSE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// Server local hour (0-23) when nightly dreaming becomes eligible to run once per day.
pub const DREAM_LOCAL_HOUR: u32 = 3;
/// Polling interval for the background nightly dream scheduler.
pub const DREAM_SCHEDULE_POLL_INTERVAL: Duration = Duration::from_secs(60);
/// Default number of dream runs returned by `GET /api/dreams`.
pub const DREAM_LIST_DEFAULT_LIMIT: usize = 20;
/// In-memory TTL for cached live provider `/models` responses.
pub const MODEL_CACHE_TTL: Duration = Duration::from_secs(600);
/// Timeout for pending OAuth PKCE browser sign-in sessions.
pub const OAUTH_SESSION_TTL: Duration = Duration::from_secs(600);
/// Minimum estimated session tokens before idle pre-expiry compaction runs.
pub const CACHE_IDLE_COMPACT_MIN_TOKENS: usize = 12_000;
/// Maximum number of concurrent idle pre-expiry compaction passes across the server.
pub const CACHE_COMPACT_MAX_CONCURRENT: usize = 2;
/// Polling interval for the background routine scheduler.
pub const ROUTINE_POLL_INTERVAL: Duration = Duration::from_secs(30);
/// Grace window before firing fast stop/steer triage for an unread mid-run user message.
pub const STEERING_TRIAGE_DELAY: Duration = Duration::from_millis(250);

// OAuth provider client IDs, endpoints, scopes, timeouts, and token cache windows
pub const OAUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
pub const REFRESH_WINDOW_SECS: i64 = 300;
pub const CACHE_STAT_TTL: Duration = Duration::from_secs(1);

pub const OPENAI_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const OPENAI_AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
pub const OPENAI_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
pub const OPENAI_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
pub const OPENAI_SCOPE: &str = "openid profile email offline_access";

pub const ANTHROPIC_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const ANTHROPIC_AUTHORIZE_URL: &str = "https://claude.ai/oauth/authorize";
pub const ANTHROPIC_TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub const ANTHROPIC_REDIRECT_URI: &str = "https://platform.claude.com/oauth/code/callback";
pub const ANTHROPIC_SCOPE: &str = "org:create_api_key user:profile user:inference";

pub const OPENROUTER_AUTHORIZATION_URL: &str = "https://openrouter.ai/auth";
pub const OPENROUTER_TOKEN_URL: &str = "https://openrouter.ai/api/v1/auth/keys";
pub const OPENROUTER_MAX_STATE_LENGTH: usize = 256;
