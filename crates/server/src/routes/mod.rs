pub mod agent_loops;
pub mod agent_progress;
mod agent_runtime_view;
pub mod agent_team;
pub mod agent_tools;
mod agent_view;
pub mod agents;
pub mod attention;
pub mod background_processes;
pub mod background_runs;
pub mod bot_tasks;
pub mod browser_sessions;
pub mod build_space;
pub mod design_space;
pub mod capabilities;
pub mod chat;
pub mod config;
pub mod conversations;
pub mod dictation;
pub mod dreams;
pub mod health;
pub mod images;
pub mod input_requests;
pub mod logs;
pub mod mcp;
pub mod metrics;
pub mod metrics_bottlenecks;
pub mod metrics_cache;
pub mod metrics_compare;
pub mod metrics_prompt_cache;
pub mod metrics_services;
pub mod metrics_subscriptions;
pub mod metrics_tool_activity;
pub mod metrics_tool_optimization;
pub mod metrics_tool_quality;
pub mod office_space;
pub mod openrouter_oauth;
pub mod pinned_instructions;
pub mod providers;
pub mod research_space;
pub mod runs;
pub mod sessions;
pub mod skills;
pub mod soul_memory;
pub mod spaces;
pub mod system;
pub mod team_activity;
pub mod telegram;
pub mod traces;
pub mod version;

/// The agent a request comes from: the Caller its caller token was issued for (ADR 0061),
/// resolved by the auth middleware; none for the operator. Nothing the request says about itself
/// names an agent.
#[derive(Debug, Clone, Default)]
pub struct RequestCaller(Option<rushdino_agent::caller::Caller>);

/// Set by the auth middleware on a request whose caller token resolved.
#[derive(Debug, Clone)]
pub struct AuthenticatedCaller(pub rushdino_agent::caller::Caller);

impl RequestCaller {
    pub fn caller(&self) -> Option<rushdino_agent::caller::Caller> {
        self.0.clone().map(|mut caller| {
            caller.permission_policy = Default::default();
            caller
        })
    }
}

#[axum::async_trait]
impl<S: Send + Sync> axum::extract::FromRequestParts<S> for RequestCaller {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<AuthenticatedCaller>()
                .map(|caller| caller.0.clone()),
        ))
    }
}
