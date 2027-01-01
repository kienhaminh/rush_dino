use axum::{Json, http::StatusCode, response::IntoResponse};
use serde::{Deserialize, Serialize};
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
    /// Autonomous work refused by an auto-pause.
    #[error("{}: {1}", .0.as_str())]
    Halted(HaltReason, String),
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
    AgentPaused,
}

impl HaltReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentPaused => "agent_paused",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    Invalid,
    Conflict,
    /// The caller may not do this at all.
    Forbidden,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApiErrorEnvelope {
    pub error: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub retryable: bool,
}

impl ApiErrorEnvelope {
    pub fn new(code: impl Into<String>, error: impl Into<String>, retryable: bool) -> Self {
        Self {
            error: error.into(),
            code: Some(code.into()),
            retryable,
        }
    }

    pub fn into_response(self, status: StatusCode) -> axum::response::Response {
        (status, Json(self)).into_response()
    }
}

impl AppError {
    /// A refusal because the caller may not do this at all, with a stable `code`.
    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::Refused {
            kind: RefusalKind::Forbidden,
            code,
            message: message.into(),
        }
    }

    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Refused { code, .. } => code,
            Self::Halted(reason, _) => reason.as_str(),
            Self::ProviderFailed(failure) => failure.kind.as_str(),
            Self::NotFound(_) => "not_found",
            Self::Validation(_) => "validation_error",
            Self::Conflict(_) => "conflict",
            Self::Provider(_) => "provider_error",
            Self::Agent(_) => "agent_error",
            Self::Config(_) => "config_error",
            Self::Db(_) | Self::Migrate(_) | Self::Io(_) => "internal_error",
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Self::ProviderFailed(failure) => failure.kind.is_retryable(),
            Self::Io(err) => matches!(
                err.kind(),
                std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
            ),
            _ => false,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> axum::response::Response {
        let code = self.error_code();
        let retryable = self.is_retryable();
        let status = match &self {
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Validation(_) => StatusCode::BAD_REQUEST,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::Halted(..) => StatusCode::LOCKED,
            Self::Refused {
                kind: RefusalKind::Invalid,
                ..
            } => StatusCode::BAD_REQUEST,
            Self::Refused {
                kind: RefusalKind::Conflict,
                ..
            } => StatusCode::CONFLICT,
            Self::Refused {
                kind: RefusalKind::Forbidden,
                ..
            } => StatusCode::FORBIDDEN,
            Self::Config(_) | Self::Provider(_) | Self::ProviderFailed(_) | Self::Agent(_) => {
                StatusCode::BAD_GATEWAY
            }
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

        ApiErrorEnvelope::new(code, client_message, retryable).into_response(status)
    }
}
