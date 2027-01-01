//! Direct-HTTP LLM providers (OpenAI, Claude, OpenRouter, Vercel AI Gateway), shared SSE
//! parser, prompt-cache policies, model catalog/registry, and `ModelClient` implementation.
pub mod cache;
pub mod catalog;
pub mod client;
pub mod sse;
pub mod transports;
pub mod types;

pub use crate::constants::{OPENROUTER_BASE_URL, VERCEL_BASE_URL};
pub use cache::{CachePolicy, CompactRequest, CompactResponse};
pub use client::{Provider, estimate_tokens};
pub use types::{AnthropicAuth, OpenAIAuth, ProviderConfig};
