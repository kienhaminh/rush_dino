//! Durable Workflow authority: operator identity, graph dispatch ownership and storage.

/// Start of a query summing the USD, in micros, that the spend-ledger rows
/// matched by the appended filter have used or still hold.
macro_rules! spent_micros_sum {
    () => {
        "SELECT COALESCE(SUM(CASE WHEN status='released' THEN 0 \
         ELSE COALESCE(actual_cost_micro_usd, estimated_cost_micro_usd) END),0) FROM spend_ledger WHERE "
    };
}

#[path = "orchestration/activation.rs"]
mod activation;
pub(crate) mod process;
pub(crate) mod task;
mod task_dispatch;
mod task_scripts;
mod workflow_dispatch;
mod workflow_functions;
mod workflow_service;
mod workflow_specs;
mod workflow_store;
mod workflow_templates;
pub(crate) mod workflow_trace;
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
pub use workflow_store::{
    BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement,
};

/// Constructed only after the request HMAC has been verified; never from actor fields.
#[derive(Clone)]
pub struct AuthenticatedOperator {
    pub(crate) id: String,
}

/// Operator identity, workflow dispatch ownership and the Workflow store.
pub struct OrchestrationService {
    store: workflow_store::WorkflowStore,
    pub(crate) spend: Arc<rushdino_agent::spend::SpendLedger>,
    pub(crate) safety: Arc<rushdino_agent::safety::Safety>,
    operator_id: Option<String>,
    graph_ownership: Option<Arc<activation::DispatchOwnership>>,
    background:
        std::sync::OnceLock<Arc<dyn rushdino_agent::background_model::BackgroundProviderSource>>,
    runtime: std::sync::OnceLock<std::sync::Weak<crate::runtime_state::RuntimeState>>,
    home: std::path::PathBuf,
    commands: std::sync::OnceLock<Arc<crate::commands::CommandService>>,
}

impl OrchestrationService {
    pub(crate) fn specs(&self) -> rushdino_agent::specs::SpecStore {
        rushdino_agent::specs::SpecStore::new(self.store.pool().clone(), self.home.clone())
    }

    pub(crate) async fn new(config: &AppConfig, pool: &SqlitePool) -> Result<Self> {
        let operator_id = if config.security.hmac_auth_enabled {
            sqlx::query("INSERT OR IGNORE INTO operator (singleton, operator_id) VALUES (1, ?)")
                .bind(uuid::Uuid::new_v4().to_string())
                .execute(pool)
                .await?;
            Some(
                sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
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
        let safety = Arc::new(
            rushdino_agent::safety::Safety::load(
                pool.clone(),
                config.limits.consecutive_failures_before_pause,
            )
            .await?,
        );
        let spend = Arc::new(rushdino_agent::spend::SpendLedger::new(
            pool.clone(),
            config.limits.clone(),
            crate::usage_pricing::usage_cost_usd,
            safety.kill_switch.clone(),
        ));
        spend.set_experiment_limits(&config.experiments);
        let service = Self {
            store: workflow_store::WorkflowStore::new(pool.clone()).with_spend(spend.clone()),
            spend,
            safety,
            operator_id,
            graph_ownership,
            background: std::sync::OnceLock::new(),
            runtime: std::sync::OnceLock::new(),
            home: config.data_dir.clone(),
            commands: std::sync::OnceLock::new(),
        };
        service.seed_processes().await?;
        Ok(service)
    }

    pub(crate) fn set_commands(&self, commands: Arc<crate::commands::CommandService>) {
        let _ = self.commands.set(commands);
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

impl From<workflow_store::StoreError> for PilotApiError {
    fn from(error: workflow_store::StoreError) -> Self {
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

pub(crate) use workflow_store::graph::validator_passed;
