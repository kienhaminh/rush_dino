use axum::{extract::State, Json};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use rushdino_agent::{RunCounts, RunListFilter};
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_providers::types::ThinkingLevel;

use crate::provider_runtime::provider_kind_label;
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigView {
    pub model_selection: rushdino_common::config::ModelSelection,
    pub thinking_level: ThinkingLevel,
    pub max_iterations: usize,
    pub max_context_tokens: usize,
}

const RECENT_LOG_LIMIT: i64 = 100;
const INCIDENT_PREVIEW_LIMIT: usize = 6;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSummaryResponse {
    pub generated_at: String,
    pub status: String,
    pub uptime_secs: u64,
    pub active_provider: String,
    pub effective_profile_id: Option<String>,
    pub background_model: Option<rushdino_common::config::BackgroundModel>,
    pub runtime_unavailable_error: Option<String>,
    pub profiles_count: usize,
    pub fallback_profile_ids: Vec<String>,
    pub runs: RunSummaryView,
    pub conversations: ConversationSummaryView,
    pub security: SecuritySummaryView,
    pub incidents: Vec<IncidentView>,
    pub agent_config: Option<AgentConfigView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummaryView {
    pub total_count: usize,
    pub active_count: usize,
    pub queued_count: usize,
    pub blocked_count: usize,
    pub failed_count: usize,
    pub most_recent_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummaryView {
    pub total_count: usize,
    pub updated_last_hour: usize,
    pub most_recent_id: Option<String>,
    pub most_recent_title: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecuritySummaryView {
    pub hmac_auth_enabled: bool,
    pub allowed_origins_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentView {
    pub id: String,
    pub level: String,
    pub target: String,
    pub message: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReportResponse {
    pub generated_at: String,
    pub status: String,
    pub summary: DoctorSummaryView,
    pub findings: Vec<DoctorFindingView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorSummaryView {
    pub error_count: usize,
    pub warn_count: usize,
    pub info_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorFindingView {
    pub code: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub action: String,
    pub fixable: bool,
}

pub async fn get_system_summary(
    State(state): State<AppState>,
) -> Result<Json<SystemSummaryResponse>> {
    let config = state.config();
    let runtime = state.runtime_status();
    let (conversations, run_counts, recent_runs) = if let Some(engine) = state.engine_opt() {
        let conversations = engine.list_conversations().await?;
        let run_counts = engine.run_counts().await?;
        let recent_runs = engine
            .list_runs(RunListFilter {
                limit: 20,
                ..RunListFilter::default()
            })
            .await?;
        (conversations, run_counts, recent_runs)
    } else {
        (
            Vec::new(),
            RunCounts {
                total: 0,
                active: 0,
                queued: 0,
                blocked: 0,
                failed: 0,
            },
            Vec::new(),
        )
    };
    let logs = state
        .runtime_logs
        .list(None, None, None, None, RECENT_LOG_LIMIT)
        .await?;

    let now = Utc::now();
    let updated_last_hour = conversations
        .iter()
        .filter(|conversation| now - conversation.updated_at <= Duration::hours(1))
        .count();
    let most_recent = conversations.first();
    let incidents = logs
        .into_iter()
        .filter(|log| matches!(log.level.as_str(), "warn" | "error" | "fatal"))
        .take(INCIDENT_PREVIEW_LIMIT)
        .map(|log| IncidentView {
            id: log.id,
            level: log.level,
            target: log.target,
            message: log.message,
            created_at: log.created_at,
        })
        .collect::<Vec<_>>();

    let degraded = run_counts.blocked > 0
        || run_counts.failed > 0
        || incidents
            .iter()
            .any(|incident| matches!(incident.level.as_str(), "error" | "fatal"));

    Ok(Json(SystemSummaryResponse {
        generated_at: now.to_rfc3339(),
        status: if degraded {
            "degraded".to_owned()
        } else {
            "healthy".to_owned()
        },
        uptime_secs: state.start_time.elapsed().as_secs(),
        active_provider: runtime
            .effective_provider_kind
            .as_ref()
            .map(provider_kind_label)
            .unwrap_or("unavailable")
            .to_owned(),
        effective_profile_id: runtime.effective_profile_id.clone(),
        background_model: config.background_model.clone(),
        runtime_unavailable_error: runtime.unavailable_error.clone(),
        profiles_count: config.profiles.len(),
        fallback_profile_ids: config.fallback_profile_ids.clone(),
        runs: RunSummaryView {
            total_count: run_counts.total,
            active_count: run_counts.active,
            queued_count: run_counts.queued,
            blocked_count: run_counts.blocked,
            failed_count: run_counts.failed,
            most_recent_id: recent_runs.first().map(|run| run.id.clone()),
        },
        conversations: ConversationSummaryView {
            total_count: conversations.len(),
            updated_last_hour,
            most_recent_id: most_recent.map(|conversation| conversation.id.clone()),
            most_recent_title: most_recent.map(|conversation| conversation.title.clone()),
        },
        security: SecuritySummaryView {
            hmac_auth_enabled: config.security.hmac_auth_enabled,
            allowed_origins_count: config.security.allowed_origins.len(),
        },
        incidents,
        agent_config: state.engine_opt().map(|engine| {
            let cfg = engine.config();
            AgentConfigView {
                model_selection: cfg.model_selection,
                thinking_level: engine.effective_thinking_level(),
                max_iterations: cfg.max_iterations,
                max_context_tokens: cfg.max_context_tokens,
            }
        }),
    }))
}

pub async fn get_doctor_report(
    State(state): State<AppState>,
) -> Result<Json<DoctorReportResponse>> {
    let config = state.config();
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let findings = build_doctor_findings(config.as_ref(), &credentials, &state.runtime_status());

    let error_count = findings
        .iter()
        .filter(|finding| finding.severity == "error")
        .count();
    let warn_count = findings
        .iter()
        .filter(|finding| finding.severity == "warn")
        .count();
    let info_count = findings
        .iter()
        .filter(|finding| finding.severity == "info")
        .count();

    Ok(Json(DoctorReportResponse {
        generated_at: Utc::now().to_rfc3339(),
        status: if error_count > 0 {
            "degraded".to_owned()
        } else if warn_count > 0 {
            "attention".to_owned()
        } else {
            "healthy".to_owned()
        },
        summary: DoctorSummaryView {
            error_count,
            warn_count,
            info_count,
        },
        findings,
    }))
}

fn build_doctor_findings(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    runtime_status: &crate::runtime_state::RuntimeStatus,
) -> Vec<DoctorFindingView> {
    let mut findings = Vec::new();

    let api_secret = credentials.api_secret.as_deref();
    if config.security.hmac_auth_enabled
        && (api_secret.is_none() || api_secret.is_some_and(|secret| secret.is_empty()))
    {
        findings.push(DoctorFindingView {
            code: "api_secret_missing".to_owned(),
            severity: "error".to_owned(),
            title: "API auth is enabled without a secret".to_owned(),
            detail: "The server is configured to require HMAC authentication, but no api_secret is present in credentials.toml.".to_owned(),
            action: "Generate or set credentials.api_secret, or disable security.hmac_auth_enabled until the secret is available.".to_owned(),
            fixable: true,
        });
    }

    if let Some(choice) = &config.background_model {
        if !config
            .profiles
            .iter()
            .any(|profile| profile.id == choice.profile_id)
            && !matches!(
                choice.profile_id.as_str(),
                "openai" | "anthropic" | "ollama"
            )
        {
            findings.push(DoctorFindingView {
                code: "background_model_missing".into(),
                severity: "error".into(),
                title: "Background provider is unavailable".into(),
                detail: format!(
                    "The selected background provider '{}' does not exist",
                    choice.profile_id
                ),
                action: "Choose a background model in Settings → Providers".into(),
                fixable: true,
            });
        } else if !profile_has_secret(credentials, &choice.profile_id)
            && !config.profiles.iter().any(|profile| {
                profile.id == choice.profile_id
                    && profile.provider_kind == rushdino_common::config::Provider::Ollama
            })
        {
            findings.push(DoctorFindingView {
                code: "background_model_uncredentialed".into(),
                severity: "warn".into(),
                title: "Background provider needs a connection".into(),
                detail: format!(
                    "Connect '{}' before running background work",
                    choice.profile_id
                ),
                action: "Connect the provider in Settings → Providers".into(),
                fixable: true,
            });
        }
    } else if !runtime_status.chat_ready {
        findings.push(DoctorFindingView {
            code: "ai_credentials_missing".into(),
            severity: "info".into(),
            title: "Connect a provider to start".into(),
            detail: "The server is running; no AI provider is connected".into(),
            action: "Connect a provider in Settings → Providers".into(),
            fixable: true,
        });
    }

    for fallback_profile_id in &config.fallback_profile_ids {
        if !config
            .profiles
            .iter()
            .any(|profile| profile.id == *fallback_profile_id)
        {
            findings.push(DoctorFindingView {
                code: format!("fallback_profile_missing:{fallback_profile_id}"),
                severity: "error".to_owned(),
                title: "Fallback profile reference is invalid".to_owned(),
                detail: format!(
                    "fallback_profile_ids contains '{fallback_profile_id}', but that profile does not exist."
                ),
                action: "Remove the missing fallback profile id or recreate the profile.".to_owned(),
                fixable: true,
            });
        }
    }

    if let Some(error) = runtime_status.unavailable_error.as_ref() {
        findings.push(DoctorFindingView {
            code: "runtime_execution_unavailable".to_owned(),
            severity: "info".to_owned(),
            title: "Connect a provider to start".to_owned(),
            detail: error.clone(),
            action: "Connect a provider in Settings → Providers.".to_owned(),
            fixable: true,
        });
    }

    findings
}

#[derive(Debug, Deserialize)]
pub struct PatchThinkingLevelRequest {
    pub level: ThinkingLevel,
}

#[derive(Debug, Serialize)]
pub struct PatchThinkingLevelResponse {
    pub level: ThinkingLevel,
}

pub async fn patch_thinking_level(
    State(state): State<crate::state::AppState>,
    axum::Json(body): axum::Json<PatchThinkingLevelRequest>,
) -> Result<axum::Json<PatchThinkingLevelResponse>> {
    *state
        .runtime
        .thinking_level_override
        .write()
        .unwrap_or_else(|e| e.into_inner()) = Some(body.level.clone());
    if let Ok(mut config) = rushdino_common::AppConfig::load_from_path(&state.config_path) {
        config.agent.thinking_level = Some(body.level.as_str().to_owned());
        let _ = config.save_to_path(&state.config_path);
    }
    Ok(axum::Json(PatchThinkingLevelResponse { level: body.level }))
}

fn profile_has_secret(credentials: &CredentialsConfig, profile_id: &str) -> bool {
    credentials.profiles.get(profile_id).is_some_and(|secret| {
        secret
            .api_key
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || secret
                .access_token
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            || secret
                .refresh_token
                .as_deref()
                .is_some_and(|value| !value.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::build_doctor_findings;
    use crate::runtime_state::RuntimeStatus;
    use rushdino_common::{AppConfig, CredentialsConfig, Provider};

    #[test]
    fn doctor_flags_missing_hmac_secret() {
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = true;
        let credentials = CredentialsConfig::default();

        let findings = build_doctor_findings(&config, &credentials, &RuntimeStatus::default());
        assert!(findings
            .iter()
            .any(|finding| finding.code == "api_secret_missing"));
    }

    #[test]
    fn doctor_flags_invalid_default_profile_execution() {
        let config = AppConfig {
            background_model: Some(rushdino_common::config::BackgroundModel::new(
                "primary".to_owned(),
                "gpt-4.1-mini".to_owned(),
            )),
            profiles: vec![rushdino_common::config::ProviderProfile {
                id: "primary".to_owned(),
                name: "Primary".to_owned(),
                provider_kind: Provider::OpenAI,
                auth_method: rushdino_common::config::AuthMethod::ApiKey,
                default_model: "gpt-4.1-mini".to_owned(),
                base_url: None,
            }],
            ..AppConfig::default()
        };
        let credentials = CredentialsConfig::default();

        let findings = build_doctor_findings(&config, &credentials, &RuntimeStatus::default());
        assert!(findings
            .iter()
            .any(|finding| finding.code == "background_model_uncredentialed"));
    }
}
