//! Research Space routes (`/api/spaces/research/*`, docs/features/research.md); the same calls
//! the web Research page makes.

use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::space_build::steering_body;
use crate::models::space_research::{
    ResearchExperiment, ResearchExperimentDetail, ResearchProject, ResearchProjectDetail,
    ResearchProjectList,
};

fn seg(value: &str) -> String {
    ApiClient::path_segment(value)
}

/// What the New experiment form or a first message creates.
#[derive(Debug, Clone, Default)]
pub struct NewExperiment {
    pub project_id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub hypothesis: Option<String>,
    pub command: Option<String>,
    pub initial_message: Option<String>,
}

impl ApiClient {
    pub async fn research_projects(&self) -> Result<Vec<ResearchProject>, ApiError> {
        Ok(self.get::<ResearchProjectList>("/api/spaces/research/projects").await?.items)
    }

    pub async fn research_project(&self, id: &str) -> Result<ResearchProjectDetail, ApiError> {
        self.get(&format!("/api/spaces/research/projects/{}", seg(id))).await
    }

    pub async fn research_experiment(&self, id: &str) -> Result<ResearchExperimentDetail, ApiError> {
        self.get(&format!("/api/spaces/research/experiments/{}", seg(id))).await
    }

    pub async fn research_create_project(&self, path: &str, name: Option<&str>) -> Result<ResearchProject, ApiError> {
        let mut body = json!({ "path": path });
        if let Some(name) = name {
            body["name"] = json!(name);
        }
        self.post_json("/api/spaces/research/projects", Some(&body)).await
    }

    pub async fn research_create_experiment(&self, input: &NewExperiment) -> Result<ResearchExperiment, ApiError> {
        let mut body = json!({ "projectId": input.project_id, "title": input.title });
        for (key, value) in [
            ("parentId", &input.parent_id),
            ("hypothesis", &input.hypothesis),
            ("command", &input.command),
            ("initialMessage", &input.initial_message),
        ] {
            if let Some(value) = value {
                body[key] = json!(value);
            }
        }
        self.post_json("/api/spaces/research/experiments", Some(&body)).await
    }

    /// Sends a message to Main, or steers its running turn when `run_id` is set.
    pub async fn research_send(&self, id: &str, message: &str, run_id: Option<&str>) -> Result<Value, ApiError> {
        let body = steering_body(message, run_id);
        self.post_json(&format!("/api/spaces/research/experiments/{}/messages", seg(id)), Some(&body)).await
    }
}
