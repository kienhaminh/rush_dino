use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceScreenSpec {
    pub id: String,
    pub label: String,
    pub route: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceBotSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub lead: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceView {
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
    pub description: String,
    pub installed: bool,
    pub enabled: bool,
    #[serde(default)]
    pub screens: Vec<SpaceScreenSpec>,
    #[serde(default)]
    pub lead_bot: Option<String>,
    #[serde(default)]
    pub bots: Vec<SpaceBotSummary>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledSpaceSpec {
    pub id: String,
    pub version: String,
    pub description: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallSpaceRequest {
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToggleSpaceRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuerySpaceRequest {
    pub tool: String,
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UninstallSpaceResponse {
    pub id: String,
    #[serde(default)]
    pub backup: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebLaunchTokenResponse {
    pub token: String,
    pub expires_in_secs: u64,
}
