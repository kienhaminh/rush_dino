//! Design Space routes (`/api/spaces/design/*`, docs/features/space-design.md, Routes); the same
//! calls the web Design page makes.

use serde::Deserialize;
use serde_json::json;

use crate::client::{ApiClient, ApiError};
use crate::models::space_build::steering_body;
use crate::models::space_design::{DesignFile, DesignFileDetail};

fn seg(value: &str) -> String {
    ApiClient::path_segment(value)
}

#[derive(Debug, Clone, Deserialize)]
struct FileList {
    #[serde(default)]
    items: Vec<DesignFile>,
}

#[derive(Debug, Clone, Deserialize)]
struct FrameText {
    content: String,
}

/// What the message route answers: the file, which names its conversation.
#[derive(Debug, Clone, Deserialize)]
pub struct DesignSent {
    pub file: DesignFile,
}

impl ApiClient {
    pub async fn design_files(&self) -> Result<Vec<DesignFile>, ApiError> {
        Ok(self.get::<FileList>("/api/spaces/design/files").await?.items)
    }

    /// Registers an existing folder as a design file.
    pub async fn design_register(&self, path: &str, name: Option<&str>) -> Result<DesignFile, ApiError> {
        let mut body = json!({ "path": path });
        if let Some(name) = name {
            body["name"] = json!(name);
        }
        self.post_json("/api/spaces/design/files", Some(&body)).await
    }

    pub async fn design_file(&self, id: &str) -> Result<DesignFileDetail, ApiError> {
        self.get(&format!("/api/spaces/design/files/{}", seg(id))).await
    }

    /// One listed frame's text; the server refuses any path that is not a listed frame.
    pub async fn design_frame(&self, id: &str, path: &str) -> Result<String, ApiError> {
        Ok(self.get::<FrameText>(&format!("/api/spaces/design/files/{}/frame?path={}", seg(id), seg(path))).await?.content)
    }

    /// Sends a message to Main on the file, or steers its running turn when `run_id` is set.
    pub async fn design_send(&self, id: &str, message: &str, page: Option<&str>, frame: Option<&str>, run_id: Option<&str>) -> Result<DesignSent, ApiError> {
        let mut body = steering_body(message, run_id);
        if let Some(page) = page {
            body["page"] = json!(page);
        }
        if let Some(frame) = frame {
            body["frame"] = json!(frame);
        }
        self.post_json(&format!("/api/spaces/design/files/{}/messages", seg(id)), Some(&body)).await
    }
}
