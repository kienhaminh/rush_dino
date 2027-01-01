//! HTTP / SSE transport layer (Axum router, HMAC auth middleware, and route handlers).
pub mod auth;
pub(crate) mod router;
pub(crate) mod routes;

pub use auth::HmacAuth;
pub use router::build_router;
