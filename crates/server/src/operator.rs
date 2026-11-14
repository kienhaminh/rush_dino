//! The single operator identity: the authenticated principal every signed request resolves to.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_common::AppError;
use serde_json::{json, Value};
use sqlx::SqlitePool;

/// Inserted only by the auth middleware once the request authenticated (ADR 0063); never from
/// actor fields.
#[derive(Clone)]
pub struct AuthenticatedOperator {
    pub(crate) id: String,
}

pub struct OperatorIdentity {
    operator_id: String,
}

impl OperatorIdentity {
    pub(crate) async fn new(pool: &SqlitePool) -> rushdino_common::Result<Self> {
        sqlx::query("INSERT OR IGNORE INTO operator (singleton, operator_id) VALUES (1, ?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .execute(pool)
            .await?;
        let operator_id =
            sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
                .fetch_one(pool)
                .await?;
        Ok(Self { operator_id })
    }

    pub(crate) fn principal(&self) -> AuthenticatedOperator {
        AuthenticatedOperator {
            id: self.operator_id.clone(),
        }
    }

    /// Resolve the authenticated operator that owns the request.
    pub(crate) fn owner(
        &self,
        principal: Option<Extension<AuthenticatedOperator>>,
    ) -> std::result::Result<String, PilotApiError> {
        match principal {
            Some(Extension(principal)) if self.operator_id == principal.id => Ok(principal.id),
            _ => Err(PilotApiError::new(
                StatusCode::UNAUTHORIZED,
                "operator_auth_required",
                "Sign the request with the configured operator credential.",
            )),
        }
    }
}

/// Structured auth/validation errors alongside unchanged application error responses.
pub enum PilotApiError {
    Setup { status: StatusCode, body: Value },
    Application(AppError),
}

impl PilotApiError {
    pub(crate) fn new(status: StatusCode, code: &str, message: &str) -> Self {
        Self::Setup {
            status,
            body: json!({"error": code, "message": message}),
        }
    }
}

impl IntoResponse for PilotApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Setup { status, body } => (status, Json(body)).into_response(),
            Self::Application(error) => error.into_response(),
        }
    }
}

impl From<AppError> for PilotApiError {
    fn from(error: AppError) -> Self {
        Self::Application(error)
    }
}
