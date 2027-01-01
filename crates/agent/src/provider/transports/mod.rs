//! Direct-HTTP provider transports (one file per vendor plus shared Chat Completions codec).
pub mod chat_completions;
pub mod claude;
pub mod openai;
pub mod openrouter;
pub mod vercel;
