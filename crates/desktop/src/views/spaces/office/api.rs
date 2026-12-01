//! Office Space routes (`/api/spaces/office/*`, docs/features/office.md, Routes); the same calls
//! the web Office page makes.

use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::space_build::steering_body;
use crate::models::space_office::{Page, PageList, PagePatch, PageSummary};

fn seg(value: &str) -> String {
    ApiClient::path_segment(value)
}

impl ApiClient {
    pub async fn office_pages(&self) -> Result<Vec<PageSummary>, ApiError> {
        Ok(self.get::<PageList>("/api/spaces/office/pages").await?.items)
    }

    pub async fn office_page(&self, id: &str) -> Result<Page, ApiError> {
        self.get(&format!("/api/spaces/office/pages/{}", seg(id))).await
    }

    /// A new empty page at the top of `section`, or under `parent_id`.
    pub async fn office_create_page(&self, section: &str, parent_id: Option<&str>) -> Result<Page, ApiError> {
        let mut body = json!({ "title": "", "section": section });
        if let Some(parent) = parent_id {
            body["parentId"] = json!(parent);
        }
        self.post_json("/api/spaces/office/pages", Some(&body)).await
    }

    pub async fn office_update_page(&self, id: &str, patch: &PagePatch) -> Result<Page, ApiError> {
        let body = serde_json::to_value(patch).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.send_json(Method::PATCH, &format!("/api/spaces/office/pages/{}", seg(id)), Some(&body)).await
    }

    pub async fn office_delete_page(&self, id: &str) -> Result<Value, ApiError> {
        self.send_json(Method::DELETE, &format!("/api/spaces/office/pages/{}", seg(id)), None).await
    }

    /// Asks Main about the page, or steers its running turn when `run_id` is set.
    pub async fn office_ask(&self, id: &str, message: &str, run_id: Option<&str>) -> Result<OfficeAsked, ApiError> {
        let body = steering_body(message, run_id);
        self.post_json(&format!("/api/spaces/office/pages/{}/messages", seg(id)), Some(&body)).await
    }
}

/// The ask route's answer: the page, which now names its conversation.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct OfficeAsked {
    pub page: Page,
}
