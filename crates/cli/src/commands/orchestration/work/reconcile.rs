use crate::{api_client::ApiClient, commands::orchestration::connections};
use rushdino_common::{
    orchestration::{parse_reconcile, ReconcileCommand, ReconcileOperation, ReconcilePayload},
    AppError, Result,
};
use serde_json::Value;
use std::path::Path;

pub(super) async fn submit(
    work: &str,
    version: u64,
    revision: Option<String>,
    path: &Path,
) -> Result<Value> {
    let command = ReconcileCommand {
        schema_version: 1,
        command_id: uuid::Uuid::new_v4().to_string(),
        operation: ReconcileOperation::Reconcile,
        expected_work_version: version,
        expected_revision_id: revision,
        payload: ReconcilePayload::default(),
    };
    let bytes = serde_json::to_vec(&command)
        .map_err(|_| AppError::Validation("Cannot serialize reconcile envelope".into()))?;
    parse_reconcile(&bytes).map_err(AppError::Validation)?;
    let retained = connections::persist_reconcile(path, work, &bytes).await?;
    post(work, &retained, &bytes).await
}

pub(super) async fn retry(work: &str, path: &Path) -> Result<Value> {
    let (retained, bytes) = connections::read_reconcile(path, work).await?;
    parse_reconcile(&bytes).map_err(AppError::Validation)?;
    post(work, &retained, &bytes).await
}

async fn post(work: &str, retained: &Path, bytes: &[u8]) -> Result<Value> {
    let result = async {
        ApiClient::try_new()?
            .pilot_post_bytes(&format!("/api/orchestration/works/{work}/commands"), bytes)
            .await
    }
    .await;
    result.map_err(|error| AppError::Agent(format!(
        "Work reconciliation failed; retained envelope: {}. Retry with `rushdino orchestration work reconcile-retry {work} --envelope {}`. {error}",
        retained.display(), retained.display()
    )))
}
