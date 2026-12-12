//! A metadata-only snapshot of one desktop-owned subtree per Space.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalRequest {
    pub action: String,
    pub token: String,
    pub device_name: String,
    // Older clients may send this field; the authenticated link controls access.
    #[serde(default, rename = "botAccess")]
    _legacy_bot_access: bool,
    #[serde(default)]
    pub entries: Vec<LocalEntry>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalEntry {
    pub id: String,
    pub path: String,
    pub kind: super::kinds::FileKind,
    pub size: Option<u64>,
    pub modified_at: Option<String>,
    #[serde(rename = "childCount")]
    pub _child_count: Option<usize>,
}

fn invalid() -> AppError {
    AppError::Validation("invalid local Space metadata".into())
}

fn validate(request: &LocalRequest) -> Result<()> {
    let token = uuid::Uuid::parse_str(&request.token).map_err(|_| invalid())?;
    if token.get_version_num() != 4
        || request.device_name.trim().is_empty()
        || request.device_name.len() > 128
        || request.device_name.contains(['/', '\\', '\0'])
        || request.device_name.chars().any(char::is_control)
        || request.entries.len() > 100_000
    {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for entry in &request.entries {
        let id = uuid::Uuid::parse_str(&entry.id).map_err(|_| invalid())?;
        if id.to_string() != entry.id
            || !ids.insert(id)
            || !paths.insert(entry.path.to_lowercase())
            || entry.path.len() > 4096
            || !entry.path.starts_with("@local/")
            || super::files::clean_path(&entry.path)? != entry.path
            || entry.path.split('/').any(|part| {
                let p = part.to_ascii_lowercase();
                part.is_empty()
                    || part.starts_with('.')
                    || part.chars().any(char::is_control)
                    || p == ".git"
                    || p == ".rushdino"
                    || p == ".env"
                    || p.starts_with(".env.")
                    || matches!(
                        p.as_str(),
                        "node_modules"
                            | "vendor"
                            | "cache"
                            | "caches"
                            | "secrets"
                            | "secrets.json"
                            | "id_rsa"
                            | "id_ed25519"
                            | "target"
                            | ".venv"
                            | "__pycache__"
                            | ".ssh"
                            | ".aws"
                            | ".gnupg"
                            | "credentials"
                            | "credentials.json"
                            | "credentials.toml"
                    )
            })
            || [".pem", ".key", ".p12", ".pfx"]
                .iter()
                .any(|suffix| entry.path.to_ascii_lowercase().ends_with(suffix))
            || entry.size.is_some_and(|s| s > i64::MAX as u64)
            || entry
                .modified_at
                .as_ref()
                .is_some_and(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
        {
            return Err(invalid());
        }
    }
    let kinds: HashMap<_, _> = request
        .entries
        .iter()
        .map(|e| (e.path.as_str(), e.kind))
        .collect();
    for entry in &request.entries {
        let mut parent = entry.path.rsplit_once('/').map(|(p, _)| p);
        while let Some(path) = parent {
            if path == "@local" {
                break;
            }
            if kinds.get(path) != Some(&super::kinds::FileKind::Folder) {
                return Err(invalid());
            }
            parent = path.rsplit_once('/').map(|(p, _)| p);
        }
    }
    Ok(())
}

pub(crate) async fn apply(pool: &SqlitePool, space_id: &str, req: LocalRequest) -> Result<()> {
    validate(&req)?;
    if !matches!(req.action.as_str(), "link" | "sync" | "unlink" | "check") {
        return Err(invalid());
    }
    let path: Option<String> = sqlx::query_scalar("SELECT path FROM spaces WHERE id = ?")
        .bind(space_id)
        .fetch_optional(pool)
        .await?;
    let path = path.ok_or_else(|| AppError::NotFound("Space".into()))?;
    // Inspect the actual directory, including case variants and dangling symlinks.
    if req.action == "link" {
        for entry in std::fs::read_dir(Path::new(&path))? {
            if entry?
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("@local")
            {
                return Err(AppError::Conflict(
                    "the Space already has a server @local entry".into(),
                ));
            }
        }
    }
    let hash = rushdino_common::digest::sha256_hex(req.token.as_bytes());
    let mut tx = pool.begin().await?;
    if req.action == "link" {
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO space_local_grants (space_id, token_hash) VALUES (?, ?)",
        )
        .bind(space_id)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() != 1 {
            return Err(AppError::Conflict("this Space is already linked".into()));
        }
    } else {
        // Acquire a write lock while checking the secret, so unlink/sync cannot race.
        let matched = sqlx::query(
            "UPDATE space_local_grants SET token_hash=token_hash WHERE space_id=? AND token_hash=?",
        )
        .bind(space_id)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
        if matched.rows_affected() != 1 {
            return Err(AppError::Refused {
                kind: rushdino_common::RefusalKind::Forbidden,
                code: "local_link_forbidden",
                message: "local link token does not match".into(),
            });
        }
    }
    if req.action == "check" {
        tx.commit().await?;
        return Ok(());
    }
    if req.action == "unlink" {
        sqlx::query("UPDATE space_local_jobs SET state='invalidated', lease_id=NULL WHERE space_id=? AND state IN ('waiting_for_device','running')")
            .bind(space_id).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
            .bind(space_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    }
    let old = sqlx::query("SELECT local_id,path FROM space_local_entries WHERE space_id=?")
        .bind(space_id)
        .fetch_all(&mut *tx)
        .await?;
    let old_by_id: HashMap<String, String> = old
        .iter()
        .map(|r| (r.get("local_id"), r.get("path")))
        .collect();
    let old_by_path: HashMap<String, &str> = old_by_id
        .iter()
        .map(|(id, path)| (path.to_lowercase(), id.as_str()))
        .collect();
    // Load historical names once, even for a folder with thousands of assets.
    let history: HashSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT path FROM space_files WHERE space_id=?1 AND path LIKE '@local/%'
         UNION SELECT path FROM space_results WHERE space_id=?1 AND path LIKE '@local/%'
         UNION SELECT path FROM space_edits WHERE space_id=?1 AND path LIKE '@local/%'",
    )
    .bind(space_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|p| p.to_lowercase())
    .collect();
    for e in &req.entries {
        let path = e.path.to_lowercase();
        if history.contains(&path) && old_by_path.get(&path).copied() != Some(e.id.as_str()) {
            return Err(AppError::Conflict(
                "a local path has existing history".into(),
            ));
        }
        // A file with no history can be replaced by an external editor or recreated after trash.
        if let Some(previous) = old_by_path.get(&path).filter(|old| **old != e.id) {
            if req.entries.iter().any(|item| item.id == *previous) {
                return Err(AppError::Conflict(
                    "a local rename overlaps another file".into(),
                ));
            }
            sqlx::query("DELETE FROM space_local_entries WHERE space_id=? AND local_id=?")
                .bind(space_id)
                .bind(previous)
                .execute(&mut *tx)
                .await?;
        }
    }
    // Stage paths first so swaps and cycles do not violate unique constraints.
    let mut renamed = Vec::new();
    for e in &req.entries {
        if let Some(old_path) = old_by_id.get(&e.id).filter(|p| *p != &e.path) {
            let temporary = format!("@local/.rushdino-rename-{}", uuid::Uuid::new_v4());
            for table in ["space_files", "space_results", "space_edits"] {
                sqlx::query(&format!(
                    "UPDATE {table} SET path=? WHERE space_id=? AND path=?"
                ))
                .bind(&temporary)
                .bind(space_id)
                .bind(old_path)
                .execute(&mut *tx)
                .await?;
            }
            renamed.push((temporary, &e.path));
        }
    }
    for (temporary, new_path) in renamed {
        for table in ["space_files", "space_results", "space_edits"] {
            sqlx::query(&format!(
                "UPDATE {table} SET path=? WHERE space_id=? AND path=?"
            ))
            .bind(new_path)
            .bind(space_id)
            .bind(&temporary)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("INSERT INTO space_local_catalogs (space_id,device_name,last_seen) VALUES (?,?,strftime('%Y-%m-%dT%H:%M:%SZ','now')) ON CONFLICT(space_id) DO UPDATE SET device_name=excluded.device_name,last_seen=excluded.last_seen")
        .bind(space_id).bind(&req.device_name).execute(&mut *tx).await?;
    sqlx::query("UPDATE space_local_entries SET active=0 WHERE space_id=?")
        .bind(space_id)
        .execute(&mut *tx)
        .await?;
    for batch in req.entries.chunks(100) {
        let mut query=sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT INTO space_local_entries (space_id,local_id,path,kind,size,modified_at,active) ");
        query.push_values(batch, |mut row, e| {
            row.push_bind(space_id)
                .push_bind(&e.id)
                .push_bind(&e.path)
                .push_bind(e.kind.as_str())
                .push_bind(e.size.map(|n| n as i64))
                .push_bind(&e.modified_at)
                .push("1");
        });
        query.push(" ON CONFLICT(space_id,local_id) DO UPDATE SET path=excluded.path,kind=excluded.kind,size=excluded.size,modified_at=excluded.modified_at,active=1");
        query.build().execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn linked(pool: &SqlitePool, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM space_local_catalogs WHERE space_id=?)",
    )
    .bind(id)
    .fetch_one(pool)
    .await?
        != 0)
}

pub(crate) async fn exists(pool: &SqlitePool, id: &str, path: &str) -> Result<bool> {
    if path == "@local" {
        return linked(pool, id).await;
    }
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND path=? AND active=1)",
    )
    .bind(id)
    .bind(path)
    .fetch_one(pool)
    .await?
        != 0)
}

pub(crate) async fn append_tree(
    pool: &SqlitePool,
    id: &str,
    entries: &mut Vec<Value>,
) -> Result<()> {
    let catalog = sqlx::query("SELECT device_name,last_seen,NOT EXISTS(SELECT 1 FROM space_local_grants g WHERE g.space_id=c.space_id) AS needs_relink FROM space_local_catalogs c WHERE space_id=?")
        .bind(id).fetch_optional(pool).await?;
    let Some(catalog) = catalog else {
        return Ok(());
    };
    // A server-side entry created externally after linking must not shadow the
    // local catalog (including on case-insensitive filesystems).
    entries.retain(|entry| {
        !entry
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| {
                path.split('/')
                    .next()
                    .is_some_and(|part| part.eq_ignore_ascii_case("@local"))
            })
    });
    let device: String = catalog.get("device_name");
    let last_seen: String = catalog.get("last_seen");
    let needs_relink: bool = catalog.get("needs_relink");
    let pending = if needs_relink {
        None
    } else {
        super::local_jobs::pending(pool, id, None).await?
    };
    entries.push(json!({"path":"@local","pendingCheck":pending, "kind":"folder", "deviceName":device, "needsRelink":needs_relink, "lastSeen":last_seen}));
    let rows = sqlx::query("SELECT local_id,path,kind,size,modified_at FROM space_local_entries WHERE space_id=? AND active=1 ORDER BY path")
        .bind(id).fetch_all(pool).await?;
    for row in rows {
        entries.push(json!({"path":row.get::<String,_>("path"),"kind":row.get::<String,_>("kind"),"size":row.get::<Option<i64>,_>("size"),"modifiedAt":row.get::<Option<String>,_>("modified_at"),"localId":row.get::<String,_>("local_id"),"deviceName":device,"needsRelink":needs_relink,"lastSeen":last_seen}));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::kinds::FileKind;
    use super::*;

    fn request(action: &str, token: &str, entries: Vec<LocalEntry>) -> LocalRequest {
        LocalRequest {
            action: action.into(),
            token: token.into(),
            device_name: "Test Mac".into(),
            _legacy_bot_access: false,
            entries,
        }
    }
    fn entry(id: &str, path: &str) -> LocalEntry {
        LocalEntry {
            id: id.into(),
            path: path.into(),
            kind: FileKind::Doc,
            size: Some(10),
            modified_at: None,
            _child_count: None,
        }
    }
    async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql("CREATE TABLE spaces(id TEXT PRIMARY KEY,path TEXT NOT NULL); CREATE TABLE space_files(space_id TEXT,path TEXT, UNIQUE(space_id,path)); CREATE TABLE space_edits(space_id TEXT,path TEXT, UNIQUE(space_id,path)); CREATE TABLE space_results(space_id TEXT,path TEXT);").execute(&pool).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../../common/migrations/20261212120000_hybrid_spaces.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../common/migrations/20261213210000_space_local_jobs.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../common/migrations/20261213210100_space_local_content.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO spaces VALUES ('s', ?)")
            .bind(dir.path().to_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
        (dir, pool)
    }
    #[tokio::test]
    async fn sync_is_authenticated_atomic_and_keeps_history_on_rename() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let wrong = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            "s",
            request("link", &token, vec![entry(&id, "@local/a.md")]),
        )
        .await
        .unwrap();
        for table in ["space_files", "space_results", "space_edits"] {
            sqlx::query(&format!("INSERT INTO {table} VALUES ('s','@local/a.md')"))
                .execute(&pool)
                .await
                .unwrap();
        }
        apply(&pool, "s", request("check", &token, vec![]))
            .await
            .unwrap();
        assert!(apply(&pool, "s", request("check", &wrong, vec![]))
            .await
            .is_err());
        assert!(apply(&pool, "s", request("sync", &wrong, vec![]))
            .await
            .is_err());
        assert!(exists(&pool, "s", "@local/a.md").await.unwrap());
        apply(
            &pool,
            "s",
            request("sync", &token, vec![entry(&id, "@local/b.md")]),
        )
        .await
        .unwrap();
        for table in ["space_files", "space_results", "space_edits"] {
            let path: String = sqlx::query_scalar(&format!("SELECT path FROM {table}"))
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(path, "@local/b.md");
        }
        apply(&pool, "s", request("sync", &token, vec![]))
            .await
            .unwrap();
        assert!(!exists(&pool, "s", "@local/b.md").await.unwrap());
        assert!(apply(
            &pool,
            "s",
            request(
                "sync",
                &token,
                vec![entry(&uuid::Uuid::new_v4().to_string(), "@local/b.md")]
            )
        )
        .await
        .is_err());
        apply(&pool, "s", request("unlink", &token, vec![]))
            .await
            .unwrap();
        let mut tree = vec![];
        append_tree(&pool, "s", &mut tree).await.unwrap();
        assert_eq!(tree[0]["needsRelink"], true);
        assert!(apply(&pool, "s", request("sync", &token, vec![]))
            .await
            .is_err());
        assert!(apply(&pool, "s", request("check", &token, vec![]))
            .await
            .is_err());
    }
    #[tokio::test]
    async fn rejects_unsafe_metadata_and_existing_server_subtree() {
        let (dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        for path in [
            "/etc/passwd",
            "@local/../secret",
            "@local/.env",
            "@local/.ssh/key",
            "@local/missing/child",
        ] {
            assert!(
                apply(&pool, "s", request("link", &token, vec![entry(&id, path)]))
                    .await
                    .is_err()
            );
        }
        std::fs::create_dir(dir.path().join("@LOCAL")).unwrap();
        assert!(apply(&pool, "s", request("link", &token, vec![]))
            .await
            .is_err());
        assert!(!linked(&pool, "s").await.unwrap());
    }
}
