//! Live turn execution, nightly dreaming, scheduled routines, task dispatch, OAuth sign-in, and realtime event streaming.
pub mod bus;
pub mod cache;
pub mod dream;
pub(crate) mod oauth;
pub(crate) mod openrouter;
pub mod routine;
pub mod runner;
pub mod task;
pub mod team;

pub use bus::{ConversationEvent, LiveDelta, RunBus, RunPlanStep, RunSnapshot};
pub use cache::CacheScheduler;
pub use dream::{is_due, run_now, start_dreamer};
pub use oauth::OAuthManager;
pub use openrouter::OpenRouterAuth;
pub(crate) use routine::{run_routine, start_routines};
pub use runner::{TurnContext, run_turn, run_turn_with, start_greeting, start_turn};
pub(crate) use runner::{start_or_steer, steer_run};
pub use task::{TaskDispatcher, start_tasks};
pub use team::TeamBridge;
