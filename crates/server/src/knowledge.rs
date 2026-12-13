//! Space-scoped OKF pages and their immutable, content-addressed revisions.
pub(crate) mod internal;

use crate::spaces::{clean_path, SpaceStore};
use rushdino_common::{AppError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnowledgePage {
    pub space_id: String,
    pub path: String,
    pub title: String,
    #[serde(rename = "type")]
    pub page_type: Option<String>,
    pub status: Option<String>,
    pub revision: String,
    pub url: String,
    pub snippet: String,
    pub generated: Option<serde_json::Value>,
    pub declared_verification: Option<serde_json::Value>,
    pub superseded_by: Option<String>,
    pub stale_after: Option<String>,
    pub stale: bool,
    pub reviewed_at: Option<String>,
    pub content: String,
}

fn parse(space_id: &str, path: &str, content: String) -> Result<KnowledgePage> {
    let mut lines = content.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return Err(AppError::Validation("not an OKF page".into()));
    }
    let mut yaml = String::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        yaml.push_str(line);
    }
    if !closed {
        return Err(AppError::Validation("invalid OKF frontmatter".into()));
    }
    let metadata: serde_yaml::Value = serde_yaml::from_str(&yaml)
        .map_err(|_| AppError::Validation("invalid OKF frontmatter".into()))?;
    let get = |key: &str| {
        metadata
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    };
    let page_type = get("type");
    if page_type.as_deref().is_none_or(|s| s.trim().is_empty())
        && path.rsplit('/').next() != Some("index.md")
    {
        return Err(AppError::Validation("not an OKF page".into()));
    }
    let title = get("title").unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_owned());
    let status = get("status");
    let generated = metadata
        .get("generated")
        .and_then(|v| serde_json::to_value(v).ok());
    let declared_verification = metadata
        .get("verified")
        .and_then(|v| serde_json::to_value(v).ok());
    let superseded_by = get("superseded_by");
    let stale_after = get("stale_after");
    let stale = stale_after.as_deref().is_some_and(|v| {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(v) {
            return t < chrono::Utc::now();
        }
        chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d")
            .map_or(true, |d| d < chrono::Utc::now().date_naive())
    });
    let revision = hex::encode(Sha256::digest(content.as_bytes()));
    let encoded: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
    let url = format!("rushdino://knowledge/{space_id}/{revision}?path={encoded}");
    let snippet = lines.collect::<String>().trim().chars().take(240).collect();
    Ok(KnowledgePage {
        space_id: space_id.to_owned(),
        path: path.to_owned(),
        title,
        page_type,
        generated,
        declared_verification,
        superseded_by,
        stale_after,
        stale,
        reviewed_at: None,
        status,
        revision,
        url,
        snippet,
        content,
    })
}

async fn ensure_published(pool: &SqlitePool, space_id: &str, path: &str) -> Result<()> {
    if let Some(id) = path
        .strip_prefix("knowledge-promotion-")
        .and_then(|p| p.strip_suffix(".md"))
    {
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM context_promotions WHERE id=? AND space_id=?")
                .bind(id)
                .bind(space_id)
                .fetch_optional(pool)
                .await?;
        if status.as_deref().is_some_and(|s| s != "applied") {
            return Err(AppError::NotFound("Knowledge page".into()));
        }
    }
    Ok(())
}

/// Opening a working OKF file in Library pins the bytes the editor actually received.
pub(crate) async fn retain_editor_revision(
    pool: &SqlitePool,
    space: &str,
    file: &serde_json::Value,
) -> Result<Option<String>> {
    let Some(path) = file["path"].as_str().filter(|p| p.ends_with(".md")) else {
        return Ok(None);
    };
    if file["truncated"].as_bool() != Some(false) {
        return Ok(None);
    }
    let Some(text) = file["content"].as_str().filter(|s| s.starts_with("---")) else {
        return Ok(None);
    };
    let Ok(page) = parse(space, path, text.to_owned()) else {
        return Ok(None);
    };
    sqlx::query("INSERT OR IGNORE INTO knowledge_revisions(space_id,path,revision,content) VALUES (?,?,?,?)").bind(space).bind(path).bind(&page.revision).bind(text).execute(pool).await?;
    Ok(Some(page.revision))
}

pub(crate) async fn snapshot_staged(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
) -> Result<KnowledgePage> {
    current(store, pool, space_id, path).await
}

async fn current(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
) -> Result<KnowledgePage> {
    let path = clean_path(path)?;
    let file = store.read(space_id, &path).await?;
    let file = &file["file"];
    if file["truncated"].as_bool() != Some(false) {
        return Err(AppError::Validation("Knowledge page is too large".into()));
    }
    let content = file["content"]
        .as_str()
        .ok_or_else(|| AppError::Validation("Knowledge page must be text".into()))?;
    let page = parse(space_id, &path, content.to_owned())?;
    sqlx::query("INSERT OR IGNORE INTO knowledge_revisions (space_id,path,revision,content) VALUES (?,?,?,?)")
        .bind(space_id).bind(&path).bind(&page.revision).bind(&page.content).execute(pool).await?;
    reviewed(pool, page).await
}

async fn reviewed(pool: &SqlitePool, mut page: KnowledgePage) -> Result<KnowledgePage> {
    page.reviewed_at = sqlx::query_scalar(
        "SELECT MAX(verified_at) FROM knowledge_reviews WHERE space_id=? AND path=? AND revision=?",
    )
    .bind(&page.space_id)
    .bind(&page.path)
    .bind(&page.revision)
    .fetch_one(pool)
    .await?;
    Ok(page)
}

pub(crate) async fn open(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
    revision: Option<&str>,
) -> Result<KnowledgePage> {
    let path = clean_path(path)?;
    let Some(revision) = revision else {
        ensure_published(pool, space_id, &path).await?;
        return current(store, pool, space_id, &path).await;
    };
    if let Some(id) = path
        .strip_prefix("knowledge-promotion-")
        .and_then(|p| p.strip_suffix(".md"))
    {
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM context_promotions WHERE id=? AND space_id=?")
                .bind(id)
                .bind(space_id)
                .fetch_optional(pool)
                .await?;
        if matches!(status.as_deref(), Some("pending" | "rejected")) {
            return Err(AppError::NotFound("Knowledge revision".into()));
        }
    }
    // Validate the Space on every access, even if its current file was removed.
    store.get(space_id).await?;
    let content: Option<String> = sqlx::query_scalar(
        "SELECT content FROM knowledge_revisions WHERE space_id=? AND path=? AND revision=?",
    )
    .bind(space_id)
    .bind(&path)
    .bind(revision)
    .fetch_optional(pool)
    .await?;
    let content = content.ok_or_else(|| AppError::NotFound("Knowledge revision".into()))?;
    reviewed(pool, parse(space_id, &path, content)?).await
}

pub(crate) async fn list(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<KnowledgePage>> {
    let tree = store.tree(space_id).await?;
    let entries = tree["entries"]
        .as_array()
        .ok_or_else(|| AppError::Validation("invalid Space tree".into()))?;
    let needle = query.unwrap_or("").trim().to_lowercase();
    let mut pages = Vec::new();
    for entry in entries {
        let Some(path) = entry["path"].as_str() else {
            continue;
        };
        if !path.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        match ensure_published(pool, space_id, path).await {
            Ok(()) => {}
            Err(AppError::NotFound(_)) => continue,
            Err(error) => return Err(error),
        }
        let page = match current(store, pool, space_id, path).await {
            Ok(page) => page,
            Err(AppError::Validation(_) | AppError::NotFound(_)) => continue,
            Err(error) => return Err(error),
        };
        if needle.is_empty()
            || page.content.to_lowercase().contains(&needle)
            || page.title.to_lowercase().contains(&needle)
        {
            let mut page = page;
            page.content.clear();
            pages.push(page);
            if pages.len() == limit {
                break;
            }
        }
    }
    Ok(pages)
}

pub(crate) async fn share(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
    revision: &str,
) -> Result<KnowledgePage> {
    ensure_published(pool, space_id, path).await?;
    let page = open(store, pool, space_id, path, Some(revision)).await?;
    sqlx::query("INSERT INTO knowledge_shares (space_id,path,revision) VALUES (?,?,?) ON CONFLICT(space_id,path) DO UPDATE SET revision=excluded.revision")
        .bind(space_id).bind(&page.path).bind(&page.revision).execute(pool).await?;
    Ok(page)
}

/// The revision of `path` that Space `space_id` shares with the team, if it shares the page.
pub(crate) async fn shared_revision(
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT revision FROM knowledge_shares WHERE space_id=? AND path=?")
            .bind(space_id)
            .bind(path)
            .fetch_optional(pool)
            .await?,
    )
}

pub(crate) async fn unshare(pool: &SqlitePool, space_id: &str, path: &str) -> Result<()> {
    let path = clean_path(path)?;
    sqlx::query("DELETE FROM knowledge_shares WHERE space_id=? AND path=?")
        .bind(space_id)
        .bind(path)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn shared(
    store: &SpaceStore,
    pool: &SqlitePool,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<KnowledgePage>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT space_id,path,revision FROM knowledge_shares ORDER BY space_id,path",
    )
    .fetch_all(pool)
    .await?;
    let needle = query.unwrap_or("").trim().to_lowercase();
    let mut pages = Vec::new();
    for (space, path, revision) in rows {
        match ensure_published(pool, &space, &path).await {
            Ok(()) => {}
            Err(AppError::NotFound(_)) => continue,
            Err(error) => return Err(error),
        }
        let page = match open(store, pool, &space, &path, Some(&revision)).await {
            Ok(page) => page,
            Err(AppError::NotFound(_) | AppError::Validation(_) | AppError::Refused { .. }) => {
                continue
            }
            Err(error) => return Err(error),
        };
        if needle.is_empty()
            || page.content.to_lowercase().contains(&needle)
            || page.title.to_lowercase().contains(&needle)
        {
            let mut page = page;
            page.content.clear();
            pages.push(page);
            if pages.len() == limit {
                break;
            }
        }
    }
    Ok(pages)
}

pub(crate) async fn save(
    store: &SpaceStore,
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
    content: String,
    expected: Option<&str>,
) -> Result<KnowledgePage> {
    let path = clean_path(path)?;
    ensure_published(pool, space_id, &path).await?;
    let desired = parse(space_id, &path, content.clone())?;
    // Capture the previous revision before replacing it, if it is an OKF page.
    if expected.is_some() {
        let previous = current(store, pool, space_id, &path).await?;
        if previous.revision != expected.unwrap_or_default()
            && previous.revision != desired.revision
        {
            return Err(AppError::Conflict(
                "Knowledge page changed since it was read".into(),
            ));
        }
    }
    let (_, revision) = store
        .write_cas(space_id, &path, content, expected, "operator")
        .await?;
    let page = current(store, pool, space_id, &path).await?;
    if page.revision != revision {
        return Err(AppError::Conflict(
            "Knowledge page changed during save".into(),
        ));
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::db;
    use std::sync::Arc;

    #[tokio::test]
    async fn catalogue_retains_exact_revisions_and_checks_space_and_path() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("runtime");
        std::fs::create_dir(&data).unwrap();
        let pool = Arc::new(db::open_and_migrate(&data.join("data.db")).await.unwrap());
        let store = SpaceStore::new(pool.clone(), data);
        let a = store.create("One").await.unwrap();
        let b = store.create("Two").await.unwrap();
        let old = "---\ntype: Decision\ntitle: Palette\nx-extra: [a, b]\n---\n# Red\n";
        let new = "---\ntype: Decision\ntitle: Palette\nx-extra: [a, b]\n---\n# Blue\n";
        std::fs::write(std::path::Path::new(&a.path).join("page.md"), old).unwrap();
        std::fs::write(std::path::Path::new(&b.path).join("page.md"), new).unwrap();
        let first = list(&store, &pool, &a.id, Some("red"), 50).await.unwrap();
        assert_eq!(first.len(), 1);
        share(&store, &pool, &a.id, "page.md", &first[0].revision)
            .await
            .unwrap();
        std::fs::write(std::path::Path::new(&a.path).join("page.md"), new).unwrap();
        let second = open(&store, &pool, &a.id, "page.md", None).await.unwrap();
        assert_ne!(first[0].revision, second.revision);
        assert_eq!(
            shared(&store, &pool, Some("red"), 50).await.unwrap()[0].revision,
            first[0].revision
        );
        unshare(&pool, &a.id, "page.md").await.unwrap();
        assert!(shared(&store, &pool, None, 50).await.unwrap().is_empty());
        assert_eq!(
            open(&store, &pool, &a.id, "page.md", Some(&first[0].revision))
                .await
                .unwrap()
                .content,
            old
        );
        assert!(save(
            &store,
            &pool,
            &a.id,
            "page.md",
            old.to_owned(),
            Some(&first[0].revision)
        )
        .await
        .is_err());
        let saved = save(
            &store,
            &pool,
            &a.id,
            "page.md",
            old.to_owned(),
            Some(&second.revision),
        )
        .await
        .unwrap();
        assert_eq!(saved.revision, first[0].revision);
        assert!(
            open(&store, &pool, &b.id, "page.md", Some(&first[0].revision))
                .await
                .is_err()
        );
        assert!(open(&store, &pool, &a.id, "../page.md", None)
            .await
            .is_err());
        std::fs::remove_file(std::path::Path::new(&a.path).join("page.md")).unwrap();
        assert_eq!(
            open(&store, &pool, &a.id, "page.md", Some(&first[0].revision))
                .await
                .unwrap()
                .content,
            old
        );
    }
}
