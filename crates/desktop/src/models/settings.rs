use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfileSummary {
    pub id: String,
    pub name: String,
    pub provider_kind: String,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub default_model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCapabilitiesResponse {
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub effective_profile_id: Option<String>,
}
