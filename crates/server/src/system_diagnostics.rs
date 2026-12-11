//! Domain logic for system summary and doctor diagnostic reports.

use chrono::{Duration, Utc};
use serde::Serialize;
use sqlx::Row;

use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppConfig, Result};
use rushdino_providers::types::ThinkingLevel;

use crate::{provider_runtime::provider_kind_label, runtime_state::RuntimeStatus, state::AppState};

const INCIDENT_PREVIEW_LIMIT: i64 = 6;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigView {
    pub thinking_level: ThinkingLevel,
    pub max_iterations: usize,
    pub max_context_tokens: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSummaryResponse {
    pub generated_at: String,
    pub status: String,
    pub uptime_secs: u64,
    pub active_provider: String,
    pub effective_profile_id: Option<String>,
    pub runtime_unavailable_error: Option<String>,
    pub profiles_count: usize,
    pub fallback_profile_ids: Vec<String>,
    pub runs: RunSummaryView,
    pub conversations: ConversationSummaryView,
    pub incidents: Vec<IncidentView>,
    pub agent_config: Option<AgentConfigView>,
    pub host: HostView,
}

/// The machine the server runs on, for a desktop that may be elsewhere.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub version: String,
    /// `Railway` or `Docker` when the server runs in one; `None` on a plain machine.
    pub platform: Option<String>,
}

impl HostView {
    pub fn current() -> Self {
        let platform = if std::env::var_os("RAILWAY_ENVIRONMENT").is_some() {
            Some("Railway")
        } else if std::path::Path::new("/.dockerenv").exists() {
            Some("Docker")
        } else {
            None
        };
        Self {
            name: crate::devices::server_display_name(),
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            platform: platform.map(str::to_owned),
        }
    }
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

pub(crate) async fn system_summary(state: &AppState) -> Result<SystemSummaryResponse> {
    let config = state.config();
    let runtime = state.runtime_status();
    let now = Utc::now();
    let engine = state.engine_opt();
    let (runs_summary, conversations_summary) = if engine.is_some() {
        let pool = state.pool();
        let cutoff = (now - Duration::hours(1)).to_rfc3339();
        let mut tx = pool.begin().await?;

        let state_rows =
            sqlx::query("SELECT state, COUNT(*) AS cnt FROM runtime_runs GROUP BY state")
                .fetch_all(&mut *tx)
                .await?;
        let mut total_count = 0usize;
        let mut active_count = 0usize;
        let mut queued_count = 0usize;
        let mut blocked_count = 0usize;
        let mut failed_count = 0usize;
        for row in state_rows {
            let run_state: String = row.get("state");
            let count = usize::try_from(row.get::<i64, _>("cnt")).unwrap_or(0);
            total_count += count;
            match run_state.as_str() {
                "running" | "awaiting_approval" | "awaiting_input" => active_count += count,
                "queued" => queued_count += count,
                "blocked" => blocked_count += count,
                "failed" => failed_count += count,
                _ => {}
            }
        }
        let most_recent_run_id: Option<String> =
            sqlx::query_scalar("SELECT id FROM runtime_runs ORDER BY created_at DESC LIMIT 1")
                .fetch_optional(&mut *tx)
                .await?;

        let (conv_total, updated_last_hour): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN julianday(updated_at) >= julianday(?2) THEN 1 ELSE 0 END), 0) \
             FROM conversations WHERE owner_id = ?1 AND kind = 'user'",
        )
        .bind(LOCAL_CONVERSATION_OWNER_ID)
        .bind(&cutoff)
        .fetch_one(&mut *tx)
        .await?;
        let most_recent_conv: Option<(String, String)> = sqlx::query_as(
            "SELECT id, title FROM conversations \
             WHERE owner_id = ?1 AND kind = 'user' \
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(LOCAL_CONVERSATION_OWNER_ID)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;

        (
            RunSummaryView {
                total_count,
                active_count,
                queued_count,
                blocked_count,
                failed_count,
                most_recent_id: most_recent_run_id,
            },
            ConversationSummaryView {
                total_count: usize::try_from(conv_total).unwrap_or(0),
                updated_last_hour: usize::try_from(updated_last_hour).unwrap_or(0),
                most_recent_id: most_recent_conv.as_ref().map(|(id, _)| id.clone()),
                most_recent_title: most_recent_conv.map(|(_, title)| title),
            },
        )
    } else {
        (
            RunSummaryView {
                total_count: 0,
                active_count: 0,
                queued_count: 0,
                blocked_count: 0,
                failed_count: 0,
                most_recent_id: None,
            },
            ConversationSummaryView {
                total_count: 0,
                updated_last_hour: 0,
                most_recent_id: None,
                most_recent_title: None,
            },
        )
    };
    let incidents = state
        .runtime_logs
        .list_incidents(INCIDENT_PREVIEW_LIMIT)
        .await?
        .into_iter()
        .map(|log| IncidentView {
            id: log.id,
            level: log.level,
            target: log.target,
            message: log.message,
            created_at: log.created_at,
        })
        .collect::<Vec<_>>();

    let degraded = runs_summary.blocked_count > 0
        || runs_summary.failed_count > 0
        || incidents
            .iter()
            .any(|incident| matches!(incident.level.as_str(), "error" | "fatal"));

    Ok(SystemSummaryResponse {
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
        runtime_unavailable_error: runtime.unavailable_error.clone(),
        profiles_count: config.profiles.len(),
        fallback_profile_ids: config.fallback_profile_ids.clone(),
        runs: runs_summary,
        conversations: conversations_summary,
        incidents,
        agent_config: engine.map(|engine| {
            let cfg = engine.config();
            AgentConfigView {
                thinking_level: engine.effective_thinking_level(),
                max_iterations: cfg.max_iterations,
                max_context_tokens: cfg.max_context_tokens,
            }
        }),
        host: HostView::current(),
    })
}

pub(crate) fn doctor_report(state: &AppState) -> DoctorReportResponse {
    let config = state.config();
    let findings = build_doctor_findings(config.as_ref(), &state.runtime_status());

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

    DoctorReportResponse {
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
    }
}

fn build_doctor_findings(
    config: &AppConfig,
    runtime_status: &RuntimeStatus,
) -> Vec<DoctorFindingView> {
    let mut findings = Vec::new();

    if !runtime_status.chat_ready {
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
