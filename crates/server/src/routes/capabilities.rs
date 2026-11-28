use axum::{extract::State, Json};
use chrono::Utc;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig, Result,
};
use serde::Serialize;

use crate::{
    local_cli::{LocalCliCapability, LocalCliProbe},
    provider_runtime::provider_kind_label,
    routes::providers::available_profiles,
    state::AppState,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCapabilitiesResponse {
    pub generated_at: String,
    pub active_provider: Option<String>,
    pub effective_profile_id: Option<String>,
    pub layers: CapabilityLayersSummary,
    /// Layer A: LLM provider connections managed by RushDino's provider transport.
    pub providers: Vec<ProviderCapabilitySummary>,
    /// Layer B: Local CLI work tools installed on this host (`cli_only` auth boundary).
    pub local_clis: Vec<LocalCliSummary>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityLayersSummary {
    pub layer_a: CapabilityLayerInfo,
    pub layer_b: CapabilityLayerInfo,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityLayerInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub auth_modes: &'static [&'static str],
    pub boundary: &'static str,
    pub description: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilitySummary {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub layer: &'static str,
    pub auth_mode: &'static str,
    pub boundary: &'static str,
    pub connected: bool,
    pub active: bool,
    pub supports_subscription_quota: bool,
    pub compliance_note: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCliSummary {
    #[serde(flatten)]
    pub cli: LocalCliCapability,
    pub layer: &'static str,
    pub auth_mode: &'static str,
    pub boundary: &'static str,
}

pub async fn get_capabilities(
    State(state): State<AppState>,
) -> Result<Json<SystemCapabilitiesResponse>> {
    let runtime = state.runtime_status();
    build_capabilities_response(
        &state.config_path,
        &state.credentials_path,
        runtime.effective_profile_id.as_deref(),
        runtime.effective_provider_kind.as_ref(),
    )
    .map(Json)
}

pub(crate) fn build_capabilities_response(
    config_path: &std::path::Path,
    credentials_path: &std::path::Path,
    effective_profile_id: Option<&str>,
    effective_provider_kind: Option<&Provider>,
) -> Result<SystemCapabilitiesResponse> {
    let config = AppConfig::load_from_path(config_path)?;
    let credentials = CredentialsConfig::load_from_path(credentials_path)?;
    let probe = LocalCliProbe::from_config(&config.local_clis);

    let providers = available_profiles(&config, &credentials)
        .into_iter()
        .map(|profile| summarize_provider(&config, &credentials, &profile, effective_profile_id))
        .collect();

    let local_clis = probe
        .detect_all()
        .into_iter()
        .map(|cli| LocalCliSummary {
            cli,
            layer: "layer_b_cli_tool",
            auth_mode: "cli_only",
            boundary: "cli_only",
        })
        .collect();

    Ok(SystemCapabilitiesResponse {
        generated_at: Utc::now().to_rfc3339(),
        active_provider: effective_provider_kind
            .map(|kind| provider_kind_label(kind).to_owned()),
        effective_profile_id: effective_profile_id.map(str::to_owned),
        layers: CapabilityLayersSummary {
            layer_a: CapabilityLayerInfo {
                id: "layer_a_llm_provider",
                label: "LLM Provider Connections (Layer A)",
                auth_modes: &["subscription_oauth", "api_key"],
                boundary: "rushdino_provider_transport",
                description: "Configured provider connections run inside RushDino's own provider transport and agent loop.",
            },
            layer_b: CapabilityLayerInfo {
                id: "layer_b_cli_tool",
                label: "Installed CLI Work Tools (Layer B)",
                auth_modes: &["cli_only"],
                boundary: "cli_only",
                description: "Standalone local CLIs run in external processes with CLI-managed auth; RushDino never extracts CLI credentials or routes Layer A inference through Layer B CLIs.",
            },
        },
        providers,
        local_clis,
    })
}

fn summarize_provider(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    profile: &ProviderProfile,
    effective_profile_id: Option<&str>,
) -> ProviderCapabilitySummary {
    let (auth_mode, boundary, connected, supports_subscription_quota, compliance_note) =
        match profile.auth_method {
            AuthMethod::OAuth => {
                let connected = credentials
                    .profiles
                    .get(&profile.id)
                    .is_some_and(|secrets| {
                        secrets
                            .access_token
                            .as_deref()
                            .is_some_and(|token| !token.trim().is_empty())
                    });
                let quota_supported = matches!(
                    profile.provider_kind,
                    Provider::OpenAI | Provider::Anthropic
                );
                let note = match profile.provider_kind {
                    Provider::Anthropic => {
                        "Claude subscription sign-in runs in RushDino's own provider transport and agent loop; protocol compatibility does not guarantee subscription eligibility, billing, or model access."
                    }
                    Provider::OpenAI => {
                        "OpenAI subscription sign-in runs in RushDino's own provider transport; account quota and model access follow the signed-in account."
                    }
                    _ => "OAuth subscription connection in RushDino's provider transport.",
                };
                (
                    "subscription_oauth",
                    "rushdino_provider_transport",
                    connected,
                    quota_supported,
                    note,
                )
            }
            AuthMethod::ApiKey => {
                let profile_key = credentials
                    .profiles
                    .get(&profile.id)
                    .is_some_and(|secrets| {
                        secrets
                            .api_key
                            .as_deref()
                            .is_some_and(|key| !key.trim().is_empty())
                    });
                let top_level_key = matches!(
                    profile.provider_kind,
                    Provider::OpenAI | Provider::Anthropic
                ) && profile.base_url.is_none()
                    && credentials
                        .secret_for(
                            &config.profiles,
                            &profile.provider_kind,
                            &AuthMethod::ApiKey,
                        )
                        .is_some();
                (
                    "api_key",
                    "rushdino_provider_transport",
                    profile_key || top_level_key,
                    false,
                    "Authenticated via operator-configured API key in RushDino's provider transport.",
                )
            }
        };

    ProviderCapabilitySummary {
        id: profile.id.clone(),
        name: profile.name.clone(),
        provider: provider_kind_label(&profile.provider_kind).to_owned(),
        layer: "layer_a_llm_provider",
        auth_mode,
        boundary,
        connected,
        active: effective_profile_id == Some(profile.id.as_str()),
        supports_subscription_quota,
        compliance_note,
    }
}
