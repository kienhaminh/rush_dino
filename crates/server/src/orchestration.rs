//! Durable workflow authority: operator identity, graph dispatch ownership and Work storage.
#[path = "orchestration/activation.rs"]
mod activation;
mod work_store;
mod workflow_service;
pub(crate) mod workflows_api;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use rushdino_common::{AppConfig, AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;
pub use work_store::{BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement};

/// Constructed only after the request HMAC has been verified; never from actor fields.
#[derive(Clone)]
pub struct AuthenticatedOperator {
    pub(crate) id: String,
}

/// Operator identity, workflow dispatch ownership and the Work store.
pub struct OrchestrationService {
    store: work_store::WorkStore,
    operator_id: Option<String>,
    graph_ownership: Option<Arc<activation::DispatchOwnership>>,
    graph_profile: std::sync::RwLock<Option<(String, String)>>,
}

impl OrchestrationService {
    pub(crate) async fn new(config: &AppConfig, pool: &SqlitePool) -> Result<Self> {
        let operator_id = if config.security.hmac_auth_enabled {
            sqlx::query("INSERT OR IGNORE INTO orchestration_operator (singleton, operator_id) VALUES (1, ?)")
                .bind(uuid::Uuid::new_v4().to_string()).execute(pool).await?;
            Some(
                sqlx::query_scalar(
                    "SELECT operator_id FROM orchestration_operator WHERE singleton = 1",
                )
                .fetch_one(pool)
                .await?,
            )
        } else {
            None
        };
        let graph_ownership = activation::DispatchOwnership::acquire_graph(
            &config.data_dir,
            pool.connect_options().get_filename(),
        )
        .ok()
        .map(Arc::new);
        Ok(Self {
            store: work_store::WorkStore::new(pool.clone()),
            operator_id,
            graph_ownership,
            graph_profile: std::sync::RwLock::new(None),
        })
    }

    pub(crate) fn principal(&self) -> Option<AuthenticatedOperator> {
        self.operator_id
            .as_ref()
            .map(|id| AuthenticatedOperator { id: id.clone() })
    }

    /// Resolve the authenticated operator that owns every workflow.
    pub(crate) fn owner(
        &self,
        principal: Option<Extension<AuthenticatedOperator>>,
    ) -> std::result::Result<String, PilotApiError> {
        match principal {
            Some(Extension(principal)) if self.operator_id.as_deref() == Some(&principal.id) => {
                Ok(principal.id)
            }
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

impl From<work_store::StoreError> for PilotApiError {
    fn from(error: work_store::StoreError) -> Self {
        let status = error.status();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            tracing::error!(error=%error, "workflow persistence unavailable");
        }
        Self::new(
            status,
            error.code(),
            "The workflow operation could not be completed; inspect its error code before retrying.",
        )
    }
}

impl From<AppError> for PilotApiError {
    fn from(error: AppError) -> Self {
        Self::Application(error)
    }
}
