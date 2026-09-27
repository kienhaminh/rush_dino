use axum::{http::StatusCode, response::IntoResponse, Json};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("database error: {0}")]
    Db(Box<sqlx::Error>),
    #[error("migration error: {0}")]
    Migrate(Box<sqlx::migrate::MigrateError>),
    #[error("configuration error: {0}")]
    Config(Box<figment::Error>),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("provider error ({}): {}", .0.kind.as_str(), .0.message)]
    ProviderFailed(crate::provider_failure::ProviderFailure),
    #[error("agent error: {0}")]
    Agent(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("validation error: {0}")]
    Validation(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("budget_exceeded: {0}")]
    BudgetExceeded(String),
    /// Autonomous work refused or aborted by the kill switch or an auto-pause.
    #[error("{}: {1}", .0.as_str())]
    Halted(HaltReason, String),
    #[error("loop detected: {0}")]
    LoopStall(String),
    /// A refusal clients can match on by `code`.
    #[error("{code}: {message}")]
    Refused {
        kind: RefusalKind,
        code: &'static str,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaltReason {
    KillSwitch,
    AgentPaused,
}

impl HaltReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KillSwitch => "kill_switch",
            Self::AgentPaused => "agent_paused",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    Invalid,
    Conflict,
}

pub type Result<T> = std::result::Result<T, AppError>;

impl From<sqlx::Error> for AppError {
    fn from(value: sqlx::Error) -> Self {
        Self::Db(Box::new(value))
    }
}

impl From<sqlx::migrate::MigrateError> for AppError {
    fn from(value: sqlx::migrate::MigrateError) -> Self {
        Self::Migrate(Box::new(value))
    }
}

impl From<figment::Error> for AppError {
    fn from(value: figment::Error) -> Self {
        Self::Config(Box::new(value))
    }
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

impl IntoResponse for AppError {
    fn into_response(self) -> axum::response::Response {
        let status = match &self {
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Validation(_) => StatusCode::BAD_REQUEST,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::BudgetExceeded(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::Halted(..) => StatusCode::LOCKED,
            Self::Refused {
                kind: RefusalKind::Invalid,
                ..
            } => StatusCode::BAD_REQUEST,
            Self::Refused {
                kind: RefusalKind::Conflict,
                ..
            } => StatusCode::CONFLICT,
            Self::Config(_)
            | Self::Provider(_)
            | Self::ProviderFailed(_)
            | Self::Agent(_)
            | Self::LoopStall(_) => StatusCode::BAD_GATEWAY,
            Self::Db(_) | Self::Migrate(_) | Self::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };

        // Internal variants must not leak implementation details (SQL fragments,
        // file paths, connection strings) to API clients.
        let client_message = match &self {
            Self::Db(_) | Self::Migrate(_) | Self::Io(_) => {
                tracing::error!(error = %self, "internal server error");
                "An internal server error occurred.".to_owned()
            }
            other => other.to_string(),
        };

        let code = match &self {
            Self::Refused { code, .. } => Some(*code),
            _ => None,
        };
        let body = Json(ErrorBody {
            error: client_message,
            code,
        });
        (status, body).into_response()
    }
}
