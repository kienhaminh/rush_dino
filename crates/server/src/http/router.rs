//! Axum router assembly: mounts all HTTP/SSE routes, CORS, and Operator HMAC authentication.
use axum::{
    Router,
    http::HeaderName,
    middleware,
    routing::{delete, get, post},
};
use tower_http::cors::{Any, CorsLayer};

use super::{
    auth, idempotency,
    routes::{
        bots, config, conversations, health, memory, oauth, openrouter, plugins, routines, runs,
        security, skills, stubs, tasks, traces,
    },
};
use crate::{constants::IDEMPOTENCY_REPLAYED_HEADER, state::AppState};

/// Builds the authenticated Axum router for [`AppState`].
pub fn build_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
        .expose_headers([HeaderName::from_static(IDEMPOTENCY_REPLAYED_HEADER)]);
    let auth_state = state.auth.clone();
    let idempotency_state = state.idempotency.clone();

    Router::new()
        // Health & host metadata
        .route("/healthz", get(health::healthz))
        .route("/api/system/summary", get(health::summary))
        .route("/api/system/capabilities", get(health::capabilities))
        .route("/api/version/status", get(health::version))
        .route("/api/dictation/capabilities", get(health::dictation))
        // Bots & direct bot chat
        .route("/api/bots", get(bots::list).post(bots::create))
        .route(
            "/api/bots/:id",
            get(bots::get).patch(bots::update).delete(bots::delete),
        )
        .route("/api/bots/:id/messages", post(bots::message))
        // Config, credentials, provider profiles, live models, and OAuth sign-in
        .route("/api/config", get(config::get).patch(config::patch))
        .route(
            "/api/credentials",
            get(config::credentials).patch(config::patch_credentials),
        )
        .route(
            "/api/profiles",
            get(config::profiles).post(config::create_profile),
        )
        .route("/api/profiles/:id", delete(config::delete_profile))
        .route("/api/profiles/:id/models", get(config::models))
        .route("/api/oauth", post(oauth::start))
        .route("/api/oauth/:id", get(oauth::status).post(oauth::complete))
        .route("/api/openrouter/auth", post(openrouter::start))
        .route("/api/openrouter/auth/:id", post(openrouter::complete))
        // Conversations & sessions
        .route(
            "/api/conversations",
            get(conversations::list).post(conversations::create),
        )
        .route(
            "/api/conversations/:id/updates",
            get(conversations::updates),
        )
        .route(
            "/api/conversations/:id/messages",
            get(conversations::messages),
        )
        .route("/api/conversations/:id/events", get(conversations::events))
        .route("/api/conversations/:id/reset", post(conversations::reset))
        // Runs & synchronous chat
        .route("/api/runs", post(runs::create))
        .route("/api/runs/:id", get(runs::get))
        .route("/api/runs/:id/steer", post(runs::steer))
        .route("/api/runs/:id/abort", post(runs::abort))
        .route("/api/chat", post(runs::chat))
        // Shared long-term memory & nightly dreaming
        .route("/api/memories", get(memory::list))
        .route("/api/memories/:id", delete(memory::delete))
        .route("/api/dreams", get(memory::dreams).post(memory::dream))
        // Plugins & progressive-disclosure skills
        .route("/api/plugins", get(plugins::list))
        .route("/api/plugins/install", post(plugins::install))
        .route(
            "/api/plugins/:id",
            axum::routing::patch(plugins::update).delete(plugins::delete),
        )
        .route("/api/skills", get(skills::list).post(skills::save))
        .route("/api/skills/:name", get(skills::get).delete(skills::delete))
        // Execution traces, token usage, and prompt-cache metrics
        .route("/api/traces", get(traces::list))
        .route("/api/traces/:id", get(traces::get))
        .route("/api/metrics", get(traces::metrics))
        // Scheduled routines
        .route("/api/routines", get(routines::list).post(routines::create))
        .route(
            "/api/routines/:id",
            get(routines::get)
                .patch(routines::update)
                .delete(routines::delete),
        )
        .route("/api/routines/:id/run", post(routines::run))
        .route("/api/routines/:id/runs", get(routines::runs))
        // Shared team task queue
        .route("/api/tasks", get(tasks::list).post(tasks::create))
        .route(
            "/api/tasks/:id",
            get(tasks::get).patch(tasks::update).delete(tasks::delete),
        )
        .route("/api/tasks/:id/cancel", post(tasks::cancel))
        // 3-Zone Machine-Wide Sandbox checkpoints, grants, and pending approvals
        .route("/api/security/checkpoints", get(security::list_checkpoints))
        .route(
            "/api/security/checkpoints/:id/restore",
            post(security::restore_checkpoint),
        )
        .route(
            "/api/security/grants",
            get(security::list_grants)
                .post(security::create_grant)
                .delete(security::delete_grant),
        )
        .route("/api/security/pending", get(security::list_pending))
        .route(
            "/api/security/pending/:id/resolve",
            post(security::resolve_pending),
        )
        // Temporary empty-list stubs for unbuilt Desktop secondary panels
        .route("/api/attention", get(stubs::empty_items))
        .route("/api/spaces", get(stubs::empty_items))
        .route("/api/channels", get(stubs::empty_items))
        .route("/api/logs", get(stubs::empty_items))
        .route("/api/providers/usage", get(stubs::empty_vec))
        .route("/api/providers/clis", get(stubs::empty_vec))
        .layer(middleware::from_fn_with_state(
            idempotency_state,
            idempotency::middleware,
        ))
        .layer(middleware::from_fn_with_state(auth_state, auth::middleware))
        .layer(cors)
        .with_state(state)
}
