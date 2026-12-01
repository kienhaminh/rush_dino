//! Build Space routes (`/api/spaces/build/*`, docs/features/spaces.md); the same calls the web
//! Build page makes.

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::space_build::{
    BackgroundProcess, BackgroundProcessLogPage, BuildFileContent, BuildFileDiff, BuildFileTree,
    BuildGitStatus, BuildOverview, BuildRepo, BuildSession, BuildSessionDetail, BuildSessionDisk,
    FolderBrowseResult, steering_body,
};

#[derive(Deserialize)]
struct Items<T> {
    items: Vec<T>,
}

fn seg(value: &str) -> String {
    ApiClient::path_segment(value)
}

fn query(value: &str) -> String {
    // Query values travel percent-encoded the same way as path segments.
    ApiClient::path_segment(value)
}

impl ApiClient {
    pub async fn build_repos(&self) -> Result<Vec<BuildRepo>, ApiError> {
        Ok(self.get::<Items<BuildRepo>>("/api/spaces/build/repos").await?.items)
    }

    pub async fn build_sessions(&self) -> Result<Vec<BuildSession>, ApiError> {
        Ok(self.get::<Items<BuildSession>>("/api/spaces/build/sessions").await?.items)
    }

    pub async fn build_session(&self, id: &str) -> Result<BuildSessionDetail, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}", seg(id))).await
    }

    pub async fn build_session_git(&self, id: &str) -> Result<BuildGitStatus, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/git", seg(id))).await
    }

    pub async fn build_session_overview(&self, id: &str) -> Result<BuildOverview, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/overview", seg(id))).await
    }

    pub async fn build_session_disk(&self, id: &str) -> Result<BuildSessionDisk, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/disk", seg(id))).await
    }

    pub async fn build_tree(&self, id: &str) -> Result<BuildFileTree, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/tree", seg(id))).await
    }

    pub async fn build_file(&self, id: &str, path: &str) -> Result<BuildFileContent, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/file?path={}", seg(id), query(path)))
            .await
    }

    pub async fn build_diff(&self, id: &str, path: &str) -> Result<BuildFileDiff, ApiError> {
        self.get(&format!("/api/spaces/build/sessions/{}/diff?path={}", seg(id), query(path)))
            .await
    }

    pub async fn build_processes(&self, id: &str) -> Result<Vec<BackgroundProcess>, ApiError> {
        let path = format!("/api/spaces/build/sessions/{}/processes", seg(id));
        Ok(self.get::<Items<BackgroundProcess>>(&path).await?.items)
    }

    pub async fn process_logs(
        &self,
        process_id: &str,
        since: Option<u64>,
    ) -> Result<BackgroundProcessLogPage, ApiError> {
        let q = since.map_or_else(|| "tail=500".to_owned(), |s| format!("since={s}"));
        self.get(&format!("/api/background-processes/{}/logs?{q}", seg(process_id))).await
    }

    pub async fn stop_process(&self, process_id: &str) -> Result<BackgroundProcess, ApiError> {
        self.post_json(&format!("/api/background-processes/{}/stop", seg(process_id)), None)
            .await
    }

    pub async fn build_browse_folders(
        &self,
        path: Option<&str>,
    ) -> Result<FolderBrowseResult, ApiError> {
        let q = path.map(|p| format!("?path={}", query(p))).unwrap_or_default();
        self.get(&format!("/api/spaces/build/folders{q}")).await
    }

    /// Adds a project from a local `path`, or a GitHub `url` cloned into `clone_into`.
    pub async fn build_create_repo(&self, body: Value) -> Result<BuildRepo, ApiError> {
        self.post_json("/api/spaces/build/repos", Some(&body)).await
    }

    pub async fn build_rename_repo(&self, id: &str, name: &str) -> Result<BuildRepo, ApiError> {
        let body = json!({ "name": name });
        self.send_json(Method::PATCH, &format!("/api/spaces/build/repos/{}", seg(id)), Some(&body))
            .await
    }

    pub async fn build_pin(&self, project: bool, id: &str, pinned: bool) -> Result<Value, ApiError> {
        let kind = if project { "repos" } else { "sessions" };
        let body = json!({ "pinned": pinned });
        self.send_json(Method::PUT, &format!("/api/spaces/build/{kind}/{}/pin", seg(id)), Some(&body))
            .await
    }

    pub async fn build_review_repo(&self, id: &str) -> Result<Value, ApiError> {
        self.post_json(&format!("/api/spaces/build/repos/{}/reviewed", seg(id)), None).await
    }

    pub async fn build_create_session(
        &self,
        repo_id: &str,
        title: &str,
        message: &str,
    ) -> Result<BuildSession, ApiError> {
        let body = json!({ "title": title, "repoId": repo_id, "initialMessage": message });
        self.post_json("/api/spaces/build/sessions", Some(&body)).await
    }

    /// Sends a prompt, or steers the running turn when `run_id` is set.
    pub async fn build_send(
        &self,
        id: &str,
        message: &str,
        run_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let body = steering_body(message, run_id);
        self.post_json(&format!("/api/spaces/build/sessions/{}/messages", seg(id)), Some(&body))
            .await
    }

    pub async fn build_delete_session(&self, id: &str, force: bool) -> Result<Value, ApiError> {
        let q = if force { "?force=true" } else { "" };
        self.send_json(Method::DELETE, &format!("/api/spaces/build/sessions/{}{q}", seg(id)), None)
            .await
    }

    pub async fn build_bootstrap_team(&self) -> Result<Value, ApiError> {
        self.post_json("/api/spaces/build/bootstrap-team", Some(&json!({}))).await
    }
}
