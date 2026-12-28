//! Shared versioned retirement for exact duplicates and explicit operator resolutions.
use rushdino_common::{AppError, Result};
use serde_json::json;
use sqlx::{Sqlite, Transaction};

use super::{
    store::{insert_change, record_in},
    DreamChange,
};

pub(super) async fn insert_applied(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
) -> Result<()> {
    let record = record_in(tx, change.record_id.as_deref().unwrap_or_default()).await?;
    if change.operation != "retire"
        || change.base_version != Some(record.version)
        || !matches!(record.status.as_str(), "active" | "waiting")
    {
        return Err(AppError::Conflict(
            "Record changed before retirement".into(),
        ));
    }
    let mut change = change.clone();
    change.decided_at = Some(change.created_at.clone());
    change.detail["undo"] =
        json!({"restore":[&record],"versions":{(record.id.as_str()):record.version+1}});
    insert_change(tx, &change).await?;
    super::undo::restore(tx, &record, "retired", &record, &change.id).await
}
