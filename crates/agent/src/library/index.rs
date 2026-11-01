use std::{
    collections::{HashMap, HashSet},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use chrono::Utc;
use rushdino_common::digest::sha256_hex;
use sqlx::{Row, SqlitePool};
use walkdir::WalkDir;

use rushdino_common::Result;

use super::{Hit, Root};

pub(super) const MAX_FILES: usize = 20_000;
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;
const TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdx", "txt", "rst", "adoc", "org", "rs", "ts", "tsx", "js", "jsx", "mjs",
    "py", "go", "java", "kt", "swift", "rb", "c", "h", "cc", "cpp", "hpp", "cs", "php", "sql",
    "sh", "zsh", "toml", "yaml", "yml", "json", "html", "css", "scss", "proto", "graphql",
];

struct Stamp {
    path: PathBuf,
    size: i64,
    mtime_ns: i64,
}

fn read_markdown(root: &Path, path: &Path) -> rushdino_security::workspace_fs::FsResult<Vec<u8>> {
    let secure = rushdino_security::workspace_fs::WorkspaceRoot::open(root, &[])?;
    let relative = path.strip_prefix(root).map_err(|_| {
        rushdino_security::workspace_fs::FsError::Denied("document is outside its root".into())
    })?;
    let relative = secure.relative(&relative.to_string_lossy())?;
    Ok(secure.read(&relative)?.bytes)
}

/// Text files under `root`, honouring Git ignore rules when it is a work tree;
/// under `uploads` only the extracted text of each upload.
fn list(root: &Path, uploads: Option<&Path>) -> Vec<Stamp> {
    if !root.is_dir() {
        return Vec::new();
    }
    let tracked = crate::workspace_fork::git_listed(root).ok().flatten();
    let mut files = Vec::new();
    let walker = WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.file_name() != ".git");
    for entry in walker.flatten() {
        if files.len() >= MAX_FILES {
            tracing::warn!(root = %root.display(), "library root exceeds {MAX_FILES} files; rest not indexed");
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let text = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| TEXT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()));
        if !text {
            continue;
        }
        if uploads.is_some_and(|dir| path.starts_with(dir)) && !super::uploads::is_text(path) {
            continue;
        }
        if let Some(tracked) = &tracked {
            let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                continue;
            };
            if !tracked.contains(relative) {
                continue;
            }
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        files.push(Stamp {
            path: path.to_path_buf(),
            size: meta.len() as i64,
            mtime_ns: meta.mtime() * 1_000_000_000 + meta.mtime_nsec(),
        });
    }
    files
}

/// Bounded Markdown-only scan used by document listing and root-link admission.
fn list_markdown(root: &Root, max_documents: usize, max_bytes: u64) -> Vec<Stamp> {
    let (documents, warnings, truncated) = super::documents::scan(root, max_documents, max_bytes);
    for warning in warnings {
        tracing::warn!(root = %root.path.display(), %warning, "Markdown document scan warning");
    }
    if truncated {
        tracing::warn!(root = %root.path.display(), "Markdown index scan was truncated");
    }
    documents
        .into_iter()
        .filter_map(|document| {
            let path = root.path.join(&document.path);
            let meta = std::fs::metadata(&path).ok()?;
            Some(Stamp {
                path,
                size: meta.len() as i64,
                mtime_ns: meta.mtime() * 1_000_000_000 + meta.mtime_nsec(),
            })
        })
        .collect()
}

/// Brings the index of `root` up to date with the files on disk.
pub(super) async fn refresh(pool: &SqlitePool, root: &Root) -> Result<()> {
    let dir = root.path.clone();
    let uploads = (root.name == "managed").then(|| dir.join("uploads"));
    let files = tokio::task::spawn_blocking(move || list(&dir, uploads.as_deref()))
        .await
        .map_err(|e| rushdino_common::AppError::Agent(format!("library scan failed: {e}")))?;
    refresh_files(pool, root, files, false).await
}

pub(super) async fn refresh_markdown(
    pool: &SqlitePool,
    root: &Root,
    max_documents: usize,
    max_bytes: u64,
) -> Result<(usize, u64)> {
    let scan_root = root.clone();
    let files =
        tokio::task::spawn_blocking(move || list_markdown(&scan_root, max_documents, max_bytes))
            .await
            .map_err(|e| rushdino_common::AppError::Agent(format!("Markdown scan failed: {e}")))?;
    let indexed_bytes = files.iter().map(|file| file.size as u64).sum();
    let indexed_files = files.len();
    refresh_files(pool, root, files, true).await?;
    Ok((indexed_files, indexed_bytes))
}

async fn refresh_files(
    pool: &SqlitePool,
    root: &Root,
    files: Vec<Stamp>,
    markdown_only: bool,
) -> Result<()> {
    let known: HashMap<String, (i64, i64, String)> = sqlx::query(
        "SELECT path, size, mtime_ns, hash FROM library_files WHERE project_id = ? AND root = ?",
    )
    .bind(&root.project_id)
    .bind(&root.name)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        (
            row.get::<String, _>("path"),
            (row.get("size"), row.get("mtime_ns"), row.get("hash")),
        )
    })
    .collect();

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut seen = HashSet::with_capacity(files.len());
    for file in files {
        let Some(path) = file.path.to_str().map(str::to_owned) else {
            continue;
        };
        seen.insert(path.clone());
        let known_file = known.get(&path);
        if known_file.is_some_and(|(size, mtime, _)| *size == file.size && *mtime == file.mtime_ns)
        {
            continue;
        }
        let bytes = if markdown_only {
            let root_path = root.path.clone();
            let file_path = file.path.clone();
            match tokio::task::spawn_blocking(move || read_markdown(&root_path, &file_path)).await {
                Ok(Ok(bytes)) if bytes.len() as u64 <= MAX_FILE_BYTES => bytes,
                _ => continue,
            }
        } else {
            let Ok(bytes) = tokio::fs::read(&file.path).await else {
                continue;
            };
            bytes
        };
        let hash = sha256_hex(&bytes);
        let unchanged = known_file.is_some_and(|(_, _, known_hash)| *known_hash == hash);
        if !unchanged {
            let Ok(content) = String::from_utf8(bytes) else {
                continue;
            };
            sqlx::query("DELETE FROM library_fts WHERE project_id = ? AND path = ?")
                .bind(&root.project_id)
                .bind(&path)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO library_fts (project_id, path, content) VALUES (?, ?, ?)")
                .bind(&root.project_id)
                .bind(&path)
                .bind(&content)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO library_files (project_id, path, root, size, mtime_ns, hash, indexed_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(project_id, path) DO UPDATE SET root = excluded.root, size = excluded.size, \
             mtime_ns = excluded.mtime_ns, hash = excluded.hash, indexed_at = excluded.indexed_at",
        )
        .bind(&root.project_id)
        .bind(&path)
        .bind(&root.name)
        .bind(file.size)
        .bind(file.mtime_ns)
        .bind(&hash)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    }
    for gone in known.keys().filter(|path| {
        !seen.contains(*path)
            && (!markdown_only
                || Path::new(path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown")
                    }))
    }) {
        sqlx::query("DELETE FROM library_fts WHERE project_id = ? AND path = ?")
            .bind(&root.project_id)
            .bind(gone)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM library_files WHERE project_id = ? AND path = ?")
            .bind(&root.project_id)
            .bind(gone)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Quotes each term so user text never reaches FTS5 query syntax.
fn match_expression(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{term}\""))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

pub(super) async fn search(
    pool: &SqlitePool,
    projects: &[String],
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>> {
    let Some(expression) = match_expression(query) else {
        return Ok(Vec::new());
    };
    if projects.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; projects.len()].join(", ");
    let sql = format!(
        "SELECT f.project_id, f.path, l.root, \
                snippet(library_fts, 2, '[', ']', '…', 24) AS snippet \
         FROM library_fts f JOIN library_files l ON l.project_id = f.project_id AND l.path = f.path \
         WHERE library_fts MATCH ? AND f.project_id IN ({placeholders}) \
           AND (l.root = 'managed' OR EXISTS (SELECT 1 FROM project_folders pf \
                WHERE pf.project_id = l.project_id AND pf.id = l.root)) \
         ORDER BY bm25(library_fts) LIMIT ?"
    );
    let mut statement = sqlx::query(&sql).bind(expression);
    for project in projects {
        statement = statement.bind(project);
    }
    let rows = statement.bind(limit as i64).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|row| Hit {
            project_id: row.get("project_id"),
            path: row.get("path"),
            root: row.get("root"),
            snippet: row.get("snippet"),
            outdated: None,
            repaired_links: Vec::new(),
        })
        .collect())
}
