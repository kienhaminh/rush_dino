//! Provider-independent pilot authority: activation, durable admission and inspection.
#[path = "orchestration/activation.rs"]
mod activation;
pub(crate) use activation::legacy_execution_blocked;
mod artifact_api;
mod cancel_service;
mod candidate_workspace;
mod coding_service;
mod connection_context;
mod connections;
pub(crate) mod graph_api;
mod graph_service;
mod invocation;
mod launch_window;
mod planning_service;
mod probe_api;
mod probe_service;
mod recovery_service;
mod result_archive;
mod resume_api;
#[path = "orchestration/work_admission.rs"]
mod work_admission;
#[path = "orchestration/work_api.rs"]
mod work_api;
#[path = "orchestration/work_budget.rs"]
mod work_budget;
mod work_store;
pub use artifact_api::work_artifact;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
pub use probe_api::{get_connections, probe_connection};
pub use resume_api::work_command;
use rushdino_common::{
    AppConfig, AppError, CredentialsConfig, PilotConfig, PilotConnectionProfile, PilotSetupError,
    Result,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;
pub use work_api::{create_work, get_work, work_events, work_plan, work_receipt};
pub use work_store::{BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement};

use crate::state::AppState;

/// Constructed only after the request HMAC has been verified; never from actor fields.
#[derive(Clone)]
pub struct AuthenticatedOperator {
    pub(crate) id: String,
}

/// Immutable startup policy, process-held ownership and the fixture dispatch authority.
pub struct OrchestrationService {
    store: work_store::WorkStore,
    launch_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
    recovery_gate: tokio::sync::Mutex<()>,
    coding_dispatch_gate: tokio::sync::Mutex<()>,
    candidate_root: std::path::PathBuf,
    cleanup_gate: tokio::sync::Mutex<()>,
    recovery_notify: std::sync::Arc<tokio::sync::Notify>,
    result_archive_root: std::path::PathBuf,
    archive_audit_cursor: std::sync::atomic::AtomicI64,
    /// Stop handles for launch intents this process committed and still owns.
    owned_launches:
        std::sync::Mutex<std::collections::HashMap<String, cancel_service::OwnedLaunch>>,
    operator_id: Option<String>,
    pilot: Option<PilotConfig>,
    setup_errors: Vec<PilotSetupError>,
    _ownership: Option<activation::DispatchOwnership>,
    activation_error: Option<&'static str>,
    execution_enabled: bool,
    graph_ownership: Option<Arc<activation::DispatchOwnership>>,
    graph_profile: std::sync::RwLock<Option<(String, String)>>,
}

impl OrchestrationService {
    pub(crate) async fn new(config: &AppConfig, pool: &SqlitePool) -> Result<Self> {
        let requested = legacy_execution_blocked(config);
        let home = config.data_dir.clone();
        let database = pool.connect_options().get_filename().to_path_buf();
        let ownership = tokio::task::spawn_blocking(move || {
            activation::DispatchOwnership::acquire(&home, &database, requested)
        })
        .await
        .map_err(|_| AppError::Agent("Dispatcher lock task failed".into()))?;
        let (ownership, mut activation_error) = match ownership {
            Ok(guard) => (Some(guard), None),
            Err(AppError::PilotSetup { code, .. }) if requested => (None, Some(code)),
            Err(error) => return Err(error),
        };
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
        let pilot = config.orchestration.pilot.clone();
        let validation_input = pilot.clone();
        let provider_profiles = config.profiles.clone();
        let setup_errors = tokio::task::spawn_blocking(move || {
            validation_input
                .map(|p| p.validate(&provider_profiles))
                .unwrap_or_default()
        })
        .await
        .map_err(|_| AppError::Agent("Pilot setup validation failed".into()))?;
        if requested
            && activation_error.is_none()
            && setup_errors.is_empty()
            && activation::legacy_is_unresolved(pool).await?
        {
            activation_error = Some("pilot_legacy_unresolved");
        }
        let execution_enabled = requested && setup_errors.is_empty() && activation_error.is_none();
        let graph_ownership = activation::DispatchOwnership::acquire_graph(
            &config.data_dir,
            pool.connect_options().get_filename(),
        )
        .ok()
        .map(Arc::new);
        let service = Self {
            store: work_store::WorkStore::new(pool.clone()),
            launch_gate: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            recovery_gate: tokio::sync::Mutex::new(()),
            coding_dispatch_gate: tokio::sync::Mutex::new(()),
            candidate_root: config.data_dir.join("pilot-candidates"),
            cleanup_gate: tokio::sync::Mutex::new(()),
            recovery_notify: std::sync::Arc::new(tokio::sync::Notify::new()),
            result_archive_root: config.data_dir.join("pilot-result-archives"),
            archive_audit_cursor: std::sync::atomic::AtomicI64::new(0),
            owned_launches: std::sync::Mutex::new(std::collections::HashMap::new()),
            _ownership: ownership,
            activation_error,
            execution_enabled,
            operator_id,
            pilot,
            setup_errors,
            graph_ownership,
            graph_profile: std::sync::RwLock::new(None),
        };
        if execution_enabled {
            service
                .fence_interrupted_policies()
                .await
                .map_err(|e| AppError::Agent(format!("Recovery policy check failed: {e}")))?;
            service
                .recover_result_archives()
                .await
                .map_err(|e| AppError::Agent(format!("Result recovery failed: {e}")))?;
            // Dispatcher ownership is held: mark interrupted launches unknown, then
            // continue pending cancellation cleanup on verified identities only.
            service
                .store
                .recover_probe_intents()
                .await
                .map_err(|e| AppError::Agent(format!("Probe recovery failed: {e}")))?;
            service
                .recover_cancellations()
                .await
                .map_err(|e| AppError::Agent(format!("Cancel recovery failed: {e}")))?;
            service
                .store
                .observe_interrupted_processes()
                .await
                .map_err(|e| AppError::Agent(format!("Process recovery failed: {e}")))?;
        }
        Ok(service)
    }

    pub(crate) fn legacy_execution_blocked(&self) -> bool {
        self.pilot
            .as_ref()
            .is_some_and(|p| p.enabled || p.exclusive)
    }

    pub(crate) fn principal(&self) -> Option<AuthenticatedOperator> {
        self.operator_id
            .as_ref()
            .map(|id| AuthenticatedOperator { id: id.clone() })
    }

    pub(crate) fn control_active(&self) -> bool {
        self.pilot.is_some()
    }

    pub(crate) fn authorize(
        &self,
        principal: Option<&AuthenticatedOperator>,
    ) -> std::result::Result<(), PilotApiError> {
        if principal.is_none() || self.operator_id.as_deref() != principal.map(|p| p.id.as_str()) {
            return Err(PilotApiError::new(
                StatusCode::UNAUTHORIZED,
                "operator_auth_required",
                "Sign the request with the configured operator credential.",
            ));
        }
        Ok(())
    }

    fn inspect(
        &self,
        principal: Option<&AuthenticatedOperator>,
        profiles: bool,
    ) -> std::result::Result<Value, PilotApiError> {
        self.authorize(principal)?;
        let pilot = self.pilot.as_ref().ok_or_else(|| {
            PilotApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "pilot_not_configured",
                "Configure orchestration.pilot locally and restart.",
            )
        })?;
        if !self.setup_errors.is_empty() {
            return Err(PilotApiError::Setup {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                body: json!({
                    "error": "pilot_setup_invalid", "errors": self.setup_errors, "execution_enabled": false,
                }),
            });
        }
        let mut result = json!({
            "schema_version": pilot.version,
            "operator_id": self.operator_id,
            "status": if self.execution_enabled { "exclusive_ready" } else if self.activation_error.is_some() { "activation_blocked" } else { "setup_only" },
            "execution_enabled": self.execution_enabled,
            "execution_reason": self.activation_error.unwrap_or(if self.execution_enabled { "activation_interlock_established" } else { "pilot_disabled" }),
            "legacy_execution_blocked": self.legacy_execution_blocked(),
            "dispatcher_owned": self._ownership.is_some() && self.legacy_execution_blocked(),
            "work_dispatch_available": self.execution_enabled && pilot.test_mode,
            "test_mode": pilot.test_mode,
            "connection_readiness": "not_probed",
            "validation": "startup_snapshot",
        });
        if profiles {
            // IDs and policy choices only: no executable paths, arguments, HOME or secrets.
            result["workspaces"] = json!(pilot
                .workspaces
                .iter()
                .map(|w| json!({
                    "id": w.id, "scope_id": w.scope_id, "budget_id": w.budget_id,
                    "connection_profile_ids": w.connection_profile_ids,
                    "tests": w.tests.iter().map(|t| &t.id).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>());
            result["scopes"] = json!(pilot.scopes);
            result["budgets"] = json!(pilot.budgets);
            // The common schema is tagged and secret-free; expose only ID/kind, never raw fields.
            result["connections"] = json!(pilot
                .connection_profiles
                .iter()
                .map(|p| {
                    let kind = match p {
                        PilotConnectionProfile::NativeCli { .. } => "native_cli",
                        PilotConnectionProfile::Api { .. } => "api",
                        PilotConnectionProfile::Fake { .. } => "fake",
                    };
                    json!({"id": p.id(), "kind": kind, "readiness": "not_probed"})
                })
                .collect::<Vec<_>>());
        }
        Ok(result)
    }
}

/// Reject auth/activation mistakes before any legacy worker or provider startup.
pub(crate) fn validate_startup(config: &AppConfig, credentials: &CredentialsConfig) -> Result<()> {
    if let Some(pilot) = &config.orchestration.pilot {
        if !config.security.hmac_auth_enabled
            || config.security.dashboard_auth_enabled
            || credentials
                .api_secret
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(AppError::PilotSetup { code: "pilot_auth_required", message: "Pilot setup requires global HMAC with a nonempty api_secret and dashboard auth disabled." });
        }
        if pilot.enabled != pilot.exclusive {
            return Err(AppError::PilotSetup { code: "pilot_exclusive_required", message: "Pilot activation requires enabled and exclusive together; both false selects setup-only mode." });
        }
    }
    Ok(())
}

/// Structured setup/auth errors alongside unchanged application error responses.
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
    pub(crate) fn restart_required() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "pilot_restart_required",
            "Stop the server, update trusted local configuration or credentials, then restart.",
        )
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

/// Inspect sanitized startup profile choices after operator authentication.
pub async fn profiles(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state
        .orchestration
        .inspect(principal.as_ref().map(|p| &p.0), true)
        .map(Json)
}

/// Report activation/setup status without consulting an inference provider.
pub async fn status(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state
        .orchestration
        .inspect(principal.as_ref().map(|p| &p.0), false)
        .map(Json)
}
