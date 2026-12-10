//! Portable OKF releases. Page identity is the source revision; the manifest separately
//! records the digest of the exported bytes, which may contain rewritten offline links.
mod archive;
pub(crate) mod reader;
mod references;
pub(crate) mod selection;

use crate::{knowledge, spaces::SpaceStore, AppState};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Request, State},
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
pub(crate) const MAX_ARCHIVE: usize = 32 * 1024 * 1024;
const MANIFEST: &str = "rushdino-manifest.json";
type Files = BTreeMap<String, Vec<u8>>;
fn invalid(message: impl std::fmt::Display) -> AppError {
    AppError::Validation(message.to_string())
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageRef {
    path: String,
    revision: String,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    #[serde(default)]
    pages: Option<Vec<PageRef>>,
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
fn add(files: &mut Files, path: &str, data: Vec<u8>) -> Result<()> {
    if !archive::path_ok(path) {
        return Err(invalid("unsafe bundle path"));
    }
    if let Some(old) = files.get(path) {
        if old == &data {
            return Ok(());
        }
        return Err(invalid("colliding bundle paths"));
    }
    if files.len() >= MAX_FILES
        || files.values().map(Vec::len).sum::<usize>() + data.len() > MAX_BYTES
    {
        return Err(invalid("bundle exceeds file or size limit"));
    }
    files.insert(path.to_owned(), data);
    Ok(())
}
async fn selected(
    store: &SpaceStore,
    pool: &SqlitePool,
    space: &str,
    selection: Selection,
) -> Result<Vec<knowledge::KnowledgePage>> {
    let mut pages = Vec::new();
    if let Some(refs) = selection.pages {
        if refs.is_empty() || refs.len() > MAX_FILES {
            return Err(invalid("select 1 to 512 pages"));
        }
        for page in refs {
            pages
                .push(knowledge::open(store, pool, space, &page.path, Some(&page.revision)).await?);
        }
    } else {
        let tree = store.tree(space).await?;
        if tree["truncated"].as_bool() == Some(true) {
            return Err(invalid(
                "Space tree is truncated; select the pages to publish",
            ));
        }
        for path in tree["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["path"].as_str())
            .filter(|p| p.ends_with(".md"))
        {
            match knowledge::open(store, pool, space, path, None).await {
                Ok(page) => pages.push(page),
                Err(AppError::NotFound(_) | AppError::Validation(_)) => continue,
                Err(e) => return Err(e),
            }
            if pages.len() > MAX_FILES {
                return Err(invalid("too many pages"));
            }
        }
    }
    if pages.is_empty() {
        return Err(invalid("no OKF pages selected"));
    }
    Ok(pages)
}
pub async fn publish(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Json(selection): Json<Selection>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let store = state.space_store();
    let pages = selected(&store, &pool, &space, selection).await?;
    let mut files = Files::new();
    let mut manifest = Manifest::default();
    for page in &pages {
        if manifest
            .pages
            .insert(page.path.clone(), page.revision.clone())
            .is_some()
        {
            return Err(invalid("a release contains one revision per path"));
        }
    }
    for page in pages {
        let text =
            references::portable(&store, &pool, &space, &page, &mut files, &mut manifest).await?;
        add(&mut files, &page.path, text.into_bytes())?;
    }
    if !files.contains_key("index.md") {
        let mut index =
            "---\nokf_version: \"0.3\"\ntitle: Knowledge release\n---\n# Knowledge release\n\n"
                .to_owned();
        for path in manifest.pages.keys() {
            index.push_str(&format!(
                "- [{}](<{}>)\n",
                path.replace(['[', ']'], ""),
                path.replace('>', "%3E")
            ));
        }
        add(&mut files, "index.md", index.into_bytes())?;
    }
    manifest.files = files
        .iter()
        .map(|(p, b)| (p.clone(), sha256_hex(b)))
        .collect();
    let metadata = serde_json::to_string(&manifest).map_err(invalid)?;
    add(&mut files, MANIFEST, metadata.as_bytes().to_vec())?;
    let archive = tokio::task::spawn_blocking(move || archive::pack(&files))
        .await
        .map_err(invalid)??;
    let id = sha256_hex(&archive);
    sqlx::query(
        "INSERT OR IGNORE INTO knowledge_releases(space_id,id,manifest,archive) VALUES (?,?,?,?)",
    )
    .bind(space)
    .bind(&id)
    .bind(metadata)
    .bind(archive)
    .execute(pool.as_ref())
    .await?;
    Ok(Json(summary(&id, &manifest)))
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

pub async fn import(State(state): State<AppState>, request: Request) -> Result<Json<Value>> {
    let bytes = to_bytes(request.into_body(), MAX_ARCHIVE)
        .await
        .map_err(invalid)?;
    let digest = sha256_hex(&bytes);
    let pool = state.pool();
    let files = tokio::task::spawn_blocking(move || archive::unpack(&bytes))
        .await
        .map_err(invalid)??;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(space) =
        sqlx::query_scalar::<_, String>("SELECT space_id FROM knowledge_bundle_imports WHERE id=?")
            .bind(&digest)
            .fetch_optional(&mut *tx)
            .await?
    {
        tx.commit().await?;
        return Ok(Json(json!({"spaceId":space})));
    }
    let root = state.config().data_dir.canonicalize()?.join("space-files");
    std::fs::create_dir_all(&root)?;
    if root.canonicalize()? != root {
        return Err(invalid("invalid managed storage directory"));
    }
    // Derive the managed directory from the archive so a crash between rename and
    // SQLite commit can be recovered on the next import of those exact bytes.
    let id = uuid::Uuid::parse_str(&digest[..32])
        .map_err(invalid)?
        .to_string();
    let path = root.join(&id);
    let name = frontmatter(std::str::from_utf8(&files["index.md"]).map_err(invalid)?)?
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Imported Knowledge")
        .to_owned();
    sqlx::query("INSERT INTO spaces(id,name,path,managed) VALUES(?,?,?,1)")
        .bind(&id)
        .bind(name)
        .bind(path.to_string_lossy().as_ref())
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO knowledge_bundle_imports(id,space_id) VALUES(?,?)")
        .bind(digest)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tokio::task::spawn_blocking(move || archive::install(&root, &path, &files))
        .await
        .map_err(invalid)??;
    tx.commit().await?;
    Ok(Json(json!({"spaceId":id})))
}
