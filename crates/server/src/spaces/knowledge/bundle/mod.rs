//! Portable OKF releases. Page identity is the source revision; the manifest separately
//! records the digest of the exported bytes, which may contain rewritten offline links.
mod archive;
pub(crate) mod reader;
mod references;
pub(crate) mod selection;

use crate::{knowledge, AppState};
use axum::{
    body::Body,
    extract::{Path, State},
    http::header,
    response::Response,
    Json,
};
use rushdino_common::{digest::sha256_hex, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};

const MAX_FILES: usize = 512;
const MAX_BYTES: usize = 24 * 1024 * 1024;
const MANIFEST: &str = "rushdino-manifest.json";
type Files = BTreeMap<String, Vec<u8>>;
fn invalid(message: impl std::fmt::Display) -> AppError {
    AppError::Validation(message.to_string())
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    pages: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    source_ids: BTreeSet<String>,
    omitted: usize,
}
fn frontmatter(text: &str) -> Result<serde_yaml::Value> {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return Err(invalid("missing OKF frontmatter"));
    }
    let mut yaml = String::new();
    for line in lines {
        if matches!(line, "---" | "...") {
            return serde_yaml::from_str(&yaml).map_err(invalid);
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    Err(invalid("incomplete OKF frontmatter"))
}
fn summary(id: &str, m: &Manifest) -> Value {
    json!({"id":id,"pages":m.pages,"files":m.files,"omitted":m.omitted})
}
async fn authorize(state: &AppState, space: &str, m: &Manifest) -> Result<()> {
    let store = state.space_store();
    let pool = state.pool();
    for (p, r) in &m.pages {
        knowledge::open(&store, &pool, space, p, Some(r)).await?;
    }
    for id in &m.source_ids {
        if !references::permitted(&pool, space, id).await? {
            return Err(AppError::NotFound("release source".into()));
        }
    }
    Ok(())
}
pub async fn list(State(state): State<AppState>, Path(space): Path<String>) -> Result<Json<Value>> {
    state.space_store().get(&space).await?;
    let rows=sqlx::query("SELECT id,manifest,created_at FROM knowledge_releases WHERE space_id=? ORDER BY created_at DESC,rowid DESC").bind(&space).fetch_all(state.pool().as_ref()).await?;
    let active = selection::active(&state.pool(), &space).await?;
    let mut items = Vec::new();
    let mut previous = BTreeMap::new();
    for r in rows.into_iter().rev() {
        let m = serde_json::from_str(r.get("manifest")).map_err(invalid)?;
        match authorize(&state, &space, &m).await {
            Ok(()) => {}
            Err(AppError::NotFound(_) | AppError::Refused { .. }) => continue,
            Err(e) => return Err(e),
        }
        let mut data = summary(r.get("id"), &m);
        data["createdAt"] = json!(r.get::<String, _>("created_at"));
        data["changes"] = selection::changes(&previous, &m.files);
        previous = m.files;
        items.push(data);
    }
    items.reverse();
    Ok(Json(json!({"items":items, "active":active})))
}
pub async fn download(
    State(state): State<AppState>,
    Path((space, id)): Path<(String, String)>,
) -> Result<Response> {
    let row =
        sqlx::query("SELECT manifest,archive FROM knowledge_releases WHERE space_id=? AND id=?")
            .bind(&space)
            .bind(&id)
            .fetch_optional(state.pool().as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound("knowledge release".into()))?;
    authorize(
        &state,
        &space,
        &serde_json::from_str(row.get("manifest")).map_err(invalid)?,
    )
    .await?;
    let bytes: Vec<u8> = row.get("archive");
    if sha256_hex(&bytes) != id {
        return Err(invalid("release checksum mismatch"));
    }
    Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=knowledge.zip",
        )
        .body(Body::from(bytes))
        .map_err(invalid)
}
