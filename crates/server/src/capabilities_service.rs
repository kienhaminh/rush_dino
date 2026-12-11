use chrono::Utc;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig, Result,
};
use serde::Serialize;

use crate::{
    local_cli::{LocalCliCache, LocalCliCapability, LocalCliProbe},
    provider_runtime::provider_kind_label,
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

pub fn build_capabilities_response(
    config_path: &std::path::Path,
    credentials_path: &std::path::Path,
    effective_profile_id: Option<&str>,
    effective_provider_kind: Option<&Provider>,
) -> Result<SystemCapabilitiesResponse> {
    let config = AppConfig::load_from_path(config_path)?;
    let credentials = CredentialsConfig::load_from_path(credentials_path)?;
    let probe = LocalCliProbe::from_config(&config.local_clis);
    Ok(build_capabilities_from_parts(
        &config,
        &credentials,
        probe.detect_all(),
        effective_profile_id,
        effective_provider_kind,
    ))
}

pub fn build_capabilities_response_cached(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    local_clis: &LocalCliCache,
    effective_profile_id: Option<&str>,
    effective_provider_kind: Option<&Provider>,
) -> SystemCapabilitiesResponse {
    let detected = local_clis.detect_all(&config.local_clis);
    build_capabilities_from_parts(
        config,
        credentials,
        detected,
        effective_profile_id,
        effective_provider_kind,
    )
}

fn build_capabilities_from_parts(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    detected_clis: Vec<LocalCliCapability>,
    effective_profile_id: Option<&str>,
    effective_provider_kind: Option<&Provider>,
) -> SystemCapabilitiesResponse {
    let providers = config
        .profiles
        .iter()
        .map(|profile| summarize_provider(credentials, profile, effective_profile_id))
        .collect();

    let local_clis = detected_clis
        .into_iter()
        .map(|cli| LocalCliSummary {
            cli,
            layer: "layer_b_cli_tool",
            auth_mode: "cli_only",
            boundary: "cli_only",
        })
        .collect();

    SystemCapabilitiesResponse {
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
    }
}

fn summarize_provider(
    credentials: &CredentialsConfig,
    profile: &ProviderProfile,
    effective_profile_id: Option<&str>,
) -> ProviderCapabilitySummary {
    let (auth_mode, boundary, connected, supports_subscription_quota, compliance_note) =
        match profile.auth_method {
            // A saved OpenAI or Anthropic API-key profile is never used.
            _ if profile.require_usable().is_err() => (
                "subscription_oauth",
                "rushdino_provider_transport",
                false,
                false,
                "OpenAI and Anthropic connect only by subscription sign-in; sign in from Settings to use this provider.",
            ),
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
                (
                    "api_key",
                    "rushdino_provider_transport",
                    profile_key,
                    false,
                    "Authenticated via operator-configured API key in RushDino's provider transport.",
                )
            }
            AuthMethod::Cli => (
                "local_cli",
                "headless_cli_transport",
                true,
                true,
                "Auto-detected local CLI executing in official headless mode.",
            ),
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
