use std::fmt;

/// Stable persistence failures consumed by the orchestration HTTP facade.
#[derive(Debug)]
pub enum StoreError {
    NotFound,
    Conflict(&'static str),
    Invalid(&'static str),
    Corrupt(&'static str),
    Unavailable(sqlx::Error),
}

impl StoreError {
    pub(crate) fn conflict(code: &'static str) -> Self {
        Self::Conflict(code)
    }

    pub(crate) fn invalid(code: &'static str) -> Self {
        Self::Invalid(code)
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Conflict(code) | Self::Invalid(code) => code,
            Self::Corrupt(_) | Self::Unavailable(_) => "persistence_unavailable",
        }
    }

    pub fn status(&self) -> axum::http::StatusCode {
        match self {
            Self::NotFound => axum::http::StatusCode::NOT_FOUND,
            Self::Conflict(_) => axum::http::StatusCode::CONFLICT,
            Self::Invalid(_) => axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            Self::Corrupt(_) | Self::Unavailable(_) => axum::http::StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(error: sqlx::Error) -> Self {
        Self::Unavailable(error)
    }
}

impl From<rushdino_common::AppError> for StoreError {
    fn from(error: rushdino_common::AppError) -> Self {
        match error {
            rushdino_common::AppError::Db(error) => Self::Unavailable(*error),
            // Only the pause trace span converts here; see workflow_trace::record_pause_tx.
            _ => Self::Corrupt("workflow pause trace"),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("resource not found"),
            Self::Conflict(code) => write!(formatter, "conflict: {code}"),
            Self::Invalid(code) => write!(formatter, "invalid request: {code}"),
            Self::Corrupt(field) => write!(formatter, "corrupt persisted {field}"),
            Self::Unavailable(_) => formatter.write_str("orchestration persistence unavailable"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unavailable(error) => Some(error),
            _ => None,
        }
    }
}
