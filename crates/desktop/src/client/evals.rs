//! Settings › Evals & System Hill-Climbing Tuning API client calls.

use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::evals::{
    EvalEstimateRequest, EvalEstimateResponse, EvalModelsResponse, EvalPromptVersionItem,
    EvalRunDetail, EvalRunSummary, EvalRunsEnvelope, EvalSuiteItem, EvalSuitesEnvelope,
    EvalTemplateItem, EvalTemplatesEnvelope, EvalVersionsEnvelope, StartEvalRunRequest,
};

impl ApiClient {
    pub async fn eval_suites(&self) -> Result<Vec<EvalSuiteItem>, ApiError> {
        Ok(self
            .get::<EvalSuitesEnvelope>("/api/evals/suites")
            .await?
            .suites)
    }

    pub async fn import_eval_suite(
        &self,
        filename: Option<&str>,
        raw_text: &str,
    ) -> Result<EvalSuiteItem, ApiError> {
        self.post_json(
            "/api/evals/suites/import",
            Some(&json!({
                "filename": filename,
                "rawText": raw_text,
            })),
        )
        .await
    }

    pub async fn delete_eval_suite(&self, id: &str) -> Result<(), ApiError> {
        let path = format!("/api/evals/suites/{}", Self::path_segment(id));
        self.send_json::<Value>(Method::DELETE, &path, None::<&Value>)
            .await
            .map(|_| ())
    }

    pub async fn eval_templates(&self) -> Result<Vec<EvalTemplateItem>, ApiError> {
        Ok(self
            .get::<EvalTemplatesEnvelope>("/api/evals/templates")
            .await?
            .templates)
    }

    pub async fn eval_models(&self) -> Result<EvalModelsResponse, ApiError> {
        self.get("/api/evals/models").await
    }

    pub async fn estimate_eval_run(
        &self,
        req: &EvalEstimateRequest,
    ) -> Result<EvalEstimateResponse, ApiError> {
        let body = json!(req);
        self.post_json("/api/evals/estimate", Some(&body)).await
    }

    pub async fn eval_runs(&self) -> Result<Vec<EvalRunSummary>, ApiError> {
        Ok(self
            .get::<EvalRunsEnvelope>("/api/evals/runs?limit=40")
            .await?
            .runs)
    }

    pub async fn start_eval_run(
        &self,
        req: &StartEvalRunRequest,
    ) -> Result<EvalRunSummary, ApiError> {
        let body = json!(req);
        self.post_json("/api/evals/runs", Some(&body)).await
    }

    pub async fn eval_run_detail(&self, id: &str) -> Result<EvalRunDetail, ApiError> {
        let path = format!("/api/evals/runs/{}", Self::path_segment(id));
        self.get(&path).await
    }

    pub async fn stop_eval_run(&self, id: &str) -> Result<EvalRunSummary, ApiError> {
        let path = format!("/api/evals/runs/{}/stop", Self::path_segment(id));
        self.post_json(&path, Some(&json!({}))).await
    }

    pub async fn apply_eval_run(
        &self,
        run_id: &str,
        iteration: Option<i64>,
    ) -> Result<EvalPromptVersionItem, ApiError> {
        let path = format!("/api/evals/runs/{}/apply", Self::path_segment(run_id));
        self.post_json(&path, Some(&json!({ "iteration": iteration })))
            .await
    }

    pub async fn eval_versions(&self) -> Result<Vec<EvalPromptVersionItem>, ApiError> {
        Ok(self
            .get::<EvalVersionsEnvelope>("/api/evals/versions?limit=40")
            .await?
            .versions)
    }

    pub async fn rollback_eval_version(
        &self,
        version_id: &str,
    ) -> Result<EvalPromptVersionItem, ApiError> {
        let path = format!(
            "/api/evals/versions/{}/rollback",
            Self::path_segment(version_id)
        );
        self.post_json(&path, Some(&json!({}))).await
    }

    pub async fn rollback_eval_bundle(&self, bundle_id: &str) -> Result<Value, ApiError> {
        let path = format!(
            "/api/evals/bundles/{}/rollback",
            Self::path_segment(bundle_id)
        );
        self.post_json(&path, Some(&json!({}))).await
    }
}
