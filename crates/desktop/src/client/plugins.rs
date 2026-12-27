//! Plugin routes: list catalog/installed plugins, install, enable/disable, and remove.

use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::brain::path_segment;
use crate::models::plugins::{PluginRecord, PluginsListResponse};

impl ApiClient {
    pub async fn list_plugins(&self) -> Result<Vec<PluginRecord>, ApiError> {
        Ok(self.get::<PluginsListResponse>("/api/plugins").await?.items)
    }

    pub async fn install_plugin(&self, id: &str) -> Result<PluginRecord, ApiError> {
        self.post_json("/api/plugins/install", Some(&json!({ "id": id })))
            .await
    }

    pub async fn update_plugin(&self, id: &str, enabled: bool) -> Result<PluginRecord, ApiError> {
        let path = format!("/api/plugins/{}", path_segment(id));
        self.send_json(Method::PATCH, &path, Some(&json!({ "enabled": enabled })))
            .await
    }

    pub async fn uninstall_plugin(&self, id: &str) -> Result<(), ApiError> {
        let path = format!("/api/plugins/{}", path_segment(id));
        self.send_json::<Value>(Method::DELETE, &path, None)
            .await
            .map(|_| ())
    }
}
