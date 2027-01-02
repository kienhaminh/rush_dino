//! Tunable defaults, limits, and timeouts for `rushdino-agent` loop, compaction, and tools.
use std::time::Duration;

// ReAct loop & guardrail defaults
pub const DEFAULT_MAX_STEPS: usize = 20;
pub const DEFAULT_TEMPERATURE: f32 = 0.2;
pub const LOOP_REPEAT_LIMIT: usize = 3;
/// Default cumulative token cap (`prompt + completion`) for unattended background runs
/// (`routine`, `task`, and `dream`). Interactive direct chat runs uncapped (`None`).
pub const BACKGROUND_MAX_TOKENS: u64 = 500_000;

// Context window & compaction defaults
pub const MAX_CONTEXT_WINDOW_TOKENS: usize = 500_000;
pub const DEFAULT_CONTEXT_WINDOW_TOKENS: usize = 128_000;
pub const COMPACTION_TRIGGER_PERCENT: usize = 80;
pub const DEFAULT_COMPACTION_KEEP_RECENT: usize = 6;
pub const COMPACTION_TEMPERATURE: f32 = 0.1;

// Built-in tool limits & timeouts
pub const BASH_DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const BASH_MIN_TIMEOUT_SECS: u64 = 1;
pub const BASH_MAX_TIMEOUT_SECS: u64 = 300;
pub const BASH_DEFAULT_MAX_OUTPUT_BYTES: usize = 16_384;

pub const READ_FILE_DEFAULT_LIMIT: usize = 200;
pub const READ_FILE_MAX_LIMIT: usize = 2_000;

pub const WEB_FETCH_DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
pub const WEB_FETCH_DEFAULT_MAX_CHARS: usize = 20_000;
pub const WEB_FETCH_MIN_MAX_CHARS: usize = 100;
pub const WEB_FETCH_MAX_ALLOWED_CHARS: usize = 50_000;
pub const WEB_FETCH_MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const WEB_FETCH_MAX_REDIRECTS: usize = 3;

pub const MAX_STATUS_CHARS: usize = 80;

// Memory defaults & limits
pub const MEMORY_SHARED_OWNER: &str = "shared";
pub const MEMORY_DEFAULT_AUTHOR: &str = "main";
pub const MEMORY_DEFAULT_SEARCH_LIMIT: usize = 10;
pub const MEMORY_MAX_SEARCH_LIMIT: usize = 50;
pub const MEMORY_PROMPT_RULE_LIMIT: usize = 15;
pub const MEMORY_MAX_TITLE_CHARS: usize = 160;
pub const MEMORY_MAX_CONTENT_CHARS: usize = 2_000;

// Dreaming (nightly recursive consolidation) defaults & limits
pub const DREAM_AUTHOR: &str = "dreaming";
pub const DREAM_MAX_STEPS: usize = 12;
pub const DREAM_TEMPERATURE: f32 = 0.2;
pub const DREAM_EPISODE_TTL_DAYS: i64 = 14;
pub const DREAM_RULE_DECAY_DAYS: i64 = 90;
pub const DREAM_MAX_ACTIVE_RULES: usize = 30;
pub const DREAM_MAX_PROFILE_RULES: usize = 8;
pub const DREAM_SESSION_READ_DEFAULT_LIMIT: i64 = 50;
pub const DREAM_SESSION_READ_MAX_LIMIT: i64 = 200;
pub const DREAM_AROUND_SEQ_BEFORE: i64 = 10;
pub const DREAM_AROUND_SEQ_AFTER: i64 = 15;
pub const DREAM_MESSAGE_PREVIEW_CHARS: usize = 1_200;

// Fresh-workspace bootstrap limits
pub const BOOTSTRAP_MAX_USER_TURNS: usize = 3;

// Plugin & skill limits
pub const SKILL_PROMPT_INDEX_LIMIT: usize = 30;
pub const SKILL_SEARCH_DEFAULT_LIMIT: usize = 10;
pub const SKILL_MAX_NAME_CHARS: usize = 64;
pub const SKILL_MAX_DESC_CHARS: usize = 400;
pub const SKILL_MAX_BODY_CHARS: usize = 32_000;

// Tracing & usage metrics limits
pub const TRACE_EXCERPT_MAX_CHARS: usize = 512;
pub const TRACE_DEFAULT_LIMIT: usize = 50;
pub const TRACE_MAX_LIMIT: usize = 200;

// Routine schedule & execution limits
pub const ROUTINE_MIN_INTERVAL_SECS: u64 = 900;
pub const ROUTINE_MAX_INTERVAL_SECS: u64 = 30 * 86_400;
pub const ROUTINE_MIN_ONCE_DELAY_SECS: i64 = 60;
pub const ROUTINE_MAX_ONCE_DELAY_SECS: i64 = 30 * 86_400;
pub const ROUTINE_RUNS_DEFAULT_LIMIT: usize = 20;
pub const ROUTINE_RUNS_MAX_LIMIT: usize = 100;
pub const ROUTINE_NO_UPDATE_SENTINEL: &str = "[NO_UPDATE]";

// Steering & triage defaults
pub const TRIAGE_MAX_TOKENS: u32 = 16;
pub const TRIAGE_TEMPERATURE: f32 = 0.0;

// Shared task queue & peer matcher limits
pub const TASK_DEFAULT_LIMIT: usize = 50;
pub const TASK_MAX_LIMIT: usize = 200;
pub const TASK_MATCH_MAX_TOKENS: u32 = 96;
pub const TASK_MATCH_TEMPERATURE: f32 = 0.0;

// LLM provider HTTP timeouts, default models, endpoints, and cache intervals
pub const DEFAULT_MAIN_MODEL: &str = "gpt-6.3-astra";

pub const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
pub const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(180);

pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";

pub const OPENAI_CODEX_RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
pub const OPENAI_JWT_AUTH_CLAIM: &str = "https://api.openai.com/auth";

pub const ANTHROPIC_DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";
pub const CLAUDE_CODE_IDENTITY: &str = "You are Claude Code, Anthropic's official CLI for Claude.";
pub const CLAUDE_CLI_USER_AGENT: &str = "claude-cli/2.1.322";
pub const ANTHROPIC_DEFAULT_MAX_TOKENS: u32 = 8_192;
/// Minimum visible-output headroom added above `thinking.budget_tokens` when `max_tokens` is unset.
pub const ANTHROPIC_THINKING_REPLY_HEADROOM: u32 = 4_096;

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const VERCEL_BASE_URL: &str = "https://ai-gateway.vercel.sh/v1";

/// Idle delay before Anthropic's 5-minute ephemeral prompt cache expires (4m 15s).
pub const ANTHROPIC_PRE_EXPIRY_IDLE: Duration = Duration::from_secs(255);
/// Idle delay before OpenAI's 10-minute baseline prompt cache expires (8m 30s).
pub const OPENAI_PRE_EXPIRY_IDLE: Duration = Duration::from_secs(510);
/// Conservative pre-expiry delay for unknown gateway models.
pub const DEFAULT_PRE_EXPIRY_IDLE: Duration = Duration::from_secs(255);

// 3-Zone Machine-Wide Sandbox defaults & limits
pub const SANDBOX_DEFAULT_DEV_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "docs.rs",
    "registry.npmjs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "proxy.golang.org",
    "sum.golang.org",
    "formulae.brew.sh",
];
pub const SANDBOX_PENDING_TTL_SECS: i64 = 600;
pub const SANDBOX_CHECKPOINT_DEFAULT_LIMIT: usize = 30;
pub const SANDBOX_CHECKPOINT_MAX_LIMIT: usize = 200;
pub const SANDBOX_PROXY_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const SANDBOX_PROXY_HEADER_TIMEOUT: Duration = Duration::from_secs(10);
pub const SANDBOX_PROXY_MAX_HEADER_BYTES: usize = 65_536;
pub const SANDBOX_BLOCKED_HOST_HEADER: &str = "X-RushDino-Blocked-Host";
