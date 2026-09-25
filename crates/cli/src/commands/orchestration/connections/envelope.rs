use std::path::{Path, PathBuf};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetainedEnvelope {
    envelope_version: u32,
    target: Target,
    /// Store command JSON as text so replay sends its original bytes unchanged.
    body: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Target {
    Probe { connection_id: String },
    Resume { work_id: String },
    Cancel { work_id: String },
    Reconcile { work_id: String },
}

pub(super) async fn persist_probe(
    path: &Path,
    connection_id: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    persist(
        path,
        Target::Probe {
            connection_id: connection_id.to_owned(),
        },
        bytes,
    )
    .await
}

pub(super) async fn read_probe(path: &Path, connection_id: &str) -> Result<(PathBuf, Vec<u8>)> {
    read(
        path,
        Target::Probe {
            connection_id: connection_id.to_owned(),
        },
    )
    .await
}

pub(super) async fn persist_resume(path: &Path, work_id: &str, bytes: &[u8]) -> Result<PathBuf> {
    persist(
        path,
        Target::Resume {
            work_id: work_id.to_owned(),
        },
        bytes,
    )
    .await
}

pub(super) async fn read_resume(path: &Path, work_id: &str) -> Result<(PathBuf, Vec<u8>)> {
    read(
        path,
        Target::Resume {
            work_id: work_id.to_owned(),
        },
    )
    .await
}

pub(super) async fn persist_cancel(path: &Path, work_id: &str, bytes: &[u8]) -> Result<PathBuf> {
    persist(
        path,
        Target::Cancel {
            work_id: work_id.to_owned(),
        },
        bytes,
    )
    .await
}

pub(super) async fn read_cancel(path: &Path, work_id: &str) -> Result<(PathBuf, Vec<u8>)> {
    read(
        path,
        Target::Cancel {
            work_id: work_id.to_owned(),
        },
    )
    .await
}

pub(in crate::commands::orchestration) async fn persist_reconcile(
    path: &Path,
    work_id: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    persist(
        path,
        Target::Reconcile {
            work_id: work_id.to_owned(),
        },
        bytes,
    )
    .await
}

pub(in crate::commands::orchestration) async fn read_reconcile(
    path: &Path,
    work_id: &str,
) -> Result<(PathBuf, Vec<u8>)> {
    read(
        path,
        Target::Reconcile {
            work_id: work_id.to_owned(),
        },
    )
    .await
}

async fn persist(path: &Path, target: Target, bytes: &[u8]) -> Result<PathBuf> {
    let body = std::str::from_utf8(bytes)
        .map_err(|_| AppError::Validation("Command envelope must be UTF-8 JSON".into()))?;
    let wrapper = RetainedEnvelope {
        envelope_version: 1,
        target,
        body: body.to_owned(),
    };
    let bytes = serde_json::to_vec(&wrapper)
        .map_err(|_| AppError::Validation("Cannot serialize retained command envelope".into()))?;
    super::super::work::persist_envelope(path, &bytes).await
}

async fn read(path: &Path, expected_target: Target) -> Result<(PathBuf, Vec<u8>)> {
    let (retained, bytes) = super::super::work::read_envelope(path).await?;
    let wrapper: RetainedEnvelope = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::Validation("Invalid retained command envelope or duplicate fields".into())
    })?;
    if wrapper.envelope_version != 1 || wrapper.target != expected_target {
        return Err(AppError::Validation(
            "Retained command envelope belongs to a different target".into(),
        ));
    }
    Ok((retained, wrapper.body.into_bytes()))
}
