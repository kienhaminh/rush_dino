//! What a Project dream reads of the Library and the metadata it keeps there (ADR 0035): each
//! Markdown document with who last changed it, the broken relative links it holds, and the
//! outdated marks and link repairs recorded over it. Marks never change a file.
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
};

use chrono::{DateTime, Utc};
use rushdino_common::{digest::sha256_hex, Result};
use serde::Serialize;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use walkdir::WalkDir;

use super::{documents, index::MAX_FILE_BYTES, Library};

/// Documents a dream reads per Project.
const MAX_DOCUMENTS: usize = 500;

/// A Library document as a dream reads it.
#[derive(Debug, Clone)]
pub struct DreamDocument {
    /// `managed`, or the linked folder's id.
    pub root: String,
    /// The root's folder on disk.
    pub root_dir: PathBuf,
    /// Relative to the root, with `/` separators.
    pub path: String,
    pub text: String,
    pub modified_at: DateTime<Utc>,
    /// Why the document receives only proposals whatever its age: it is in the repository, a
    /// Spec, or has a human edit.
    pub held: Option<&'static str>,
}

/// A broken relative link in a document, with the one document that it most likely means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repair {
    pub link: String,
    /// The link that reaches the document, relative to the linking one.
    pub target: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub id: String,
    pub root: String,
    pub path: String,
    /// `outdated` or `link`.
    pub kind: String,
    pub link: Option<String>,
    pub target: Option<String>,
    pub reason: Option<String>,
    pub change_id: String,
    pub created_at: String,
    /// The SHA-256 of the document text the mark was judged on.
    #[serde(skip)]
    pub hash: Option<String>,
}

impl Library {
    /// The Project's Markdown documents: its managed folder without uploads, then each linked
    /// folder, at most [`MAX_DOCUMENTS`] in all.
    pub async fn dream_documents(&self, project_id: &str) -> Result<Vec<DreamDocument>> {
        let roots = self.roots(project_id).await?;
        let writes: HashMap<String, (String, bool)> = sqlx::query(
            "SELECT path, hash, human_edited FROM library_agent_writes WHERE project_id=?1",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| {
            (
                row.get::<String, _>("path"),
                (row.get("hash"), row.get::<i64, _>("human_edited") != 0),
            )
        })
        .collect();
        tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            for root in &roots {
                let remaining = MAX_DOCUMENTS.saturating_sub(found.len());
                let paths = if root.name == "managed" {
                    managed_markdown(&root.path, remaining)
                } else {
                    documents::scan(root, remaining, 32 * 1024 * 1024)
                        .0
                        .into_iter()
                        .map(|document| document.path)
                        .collect()
                };
                for path in paths {
                    let file = root.path.join(&path);
                    let Ok(meta) = std::fs::symlink_metadata(&file) else {
                        continue;
                    };
                    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&file) else {
                        continue;
                    };
                    let held = if root.name != "managed" {
                        Some("the document is in the repository")
                    } else if path.starts_with("specs/") {
                        Some("the document is a Spec")
                    } else {
                        match writes.get(&path) {
                            Some((hash, false)) if *hash == sha256_hex(text.as_bytes()) => None,
                            _ => Some("the document has a human edit"),
                        }
                    };
                    found.push(DreamDocument {
                        root: root.name.clone(),
                        root_dir: root.path.clone(),
                        path,
                        modified_at: meta
                            .modified()
                            .map(DateTime::<Utc>::from)
                            .unwrap_or_else(|_| Utc::now()),
                        text,
                        held,
                    });
                }
            }
            found
        })
        .await
        .map_err(|error| rushdino_common::AppError::Agent(format!("Library scan failed: {error}")))
    }

    /// Records that a Project agent wrote managed document `path` (relative to the managed
    /// folder), whose content before was `before` (`None` when it did not exist).
    pub async fn record_agent_write(
        &self,
        project_id: &str,
        path: &str,
        before: Option<&[u8]>,
        after: &[u8],
    ) -> Result<()> {
        let previous: Option<String> = sqlx::query_scalar(
            "SELECT hash FROM library_agent_writes WHERE project_id=?1 AND path=?2",
        )
        .bind(project_id)
        .bind(path)
        .fetch_optional(&self.pool)
        .await?;
        let edited_before =
            before.is_some_and(|before| previous.as_deref() != Some(sha256_hex(before).as_str()));
        sqlx::query(
            "INSERT INTO library_agent_writes (project_id, path, hash, human_edited, written_at) \
             VALUES (?1,?2,?3,?4,?5) ON CONFLICT(project_id, path) DO UPDATE SET \
             hash=excluded.hash, human_edited=MAX(human_edited, excluded.human_edited), \
             written_at=excluded.written_at",
        )
        .bind(project_id)
        .bind(path)
        .bind(sha256_hex(after))
        .bind(i64::from(edited_before))
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The Project's marks that stand, oldest first. A mark lapses once its document's content
    /// is no longer the content it was judged on.
    pub async fn marks(&self, project_id: &str) -> Result<Vec<Mark>> {
        let roots = self.roots(project_id).await?;
        let marks = marks(&self.pool, project_id).await?;
        tokio::task::spawn_blocking(move || {
            marks
                .into_iter()
                .filter(|mark| {
                    let Some(root) = roots.iter().find(|root| root.name == mark.root) else {
                        return false;
                    };
                    mark.hash.as_ref().is_none_or(|hash| {
                        std::fs::read(root.path.join(&mark.path))
                            .is_ok_and(|bytes| sha256_hex(&bytes) == *hash)
                    })
                })
                .collect()
        })
        .await
        .map_err(|error| rushdino_common::AppError::Agent(format!("Library marks failed: {error}")))
    }
}

async fn marks(pool: &SqlitePool, project_id: &str) -> Result<Vec<Mark>> {
    sqlx::query(
        "SELECT id, root, path, kind, link, target, reason, change_id, created_at, hash \
         FROM library_marks WHERE project_id=?1 AND undone_at IS NULL ORDER BY created_at, rowid",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        Ok(Mark {
            id: row.try_get("id")?,
            root: row.try_get("root")?,
            path: row.try_get("path")?,
            kind: row.try_get("kind")?,
            link: row.try_get("link")?,
            target: row.try_get("target")?,
            reason: row.try_get("reason")?,
            change_id: row.try_get("change_id")?,
            created_at: row.try_get("created_at")?,
            hash: row.try_get("hash")?,
        })
    })
    .collect()
}

/// Writes a mark for change `change_id`; returns its id.
pub(crate) async fn insert_mark(
    tx: &mut Transaction<'_, Sqlite>,
    project_id: &str,
    mark: &Mark,
) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO library_marks \
         (id, project_id, root, path, kind, link, target, reason, change_id, created_at, hash) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )
    .bind(&id)
    .bind(project_id)
    .bind(&mark.root)
    .bind(&mark.path)
    .bind(&mark.kind)
    .bind(&mark.link)
    .bind(&mark.target)
    .bind(&mark.reason)
    .bind(&mark.change_id)
    .bind(Utc::now().to_rfc3339())
    .bind(&mark.hash)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Undoes mark `id`; `false` when it was already undone.
pub(crate) async fn undo_mark(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<bool> {
    let undone =
        sqlx::query("UPDATE library_marks SET undone_at=?2 WHERE id=?1 AND undone_at IS NULL")
            .bind(id)
            .bind(Utc::now().to_rfc3339())
            .execute(&mut **tx)
            .await?;
    Ok(undone.rows_affected() == 1)
}

/// Markdown files under the managed folder, without uploads, relative and sorted.
fn managed_markdown(root: &Path, limit: usize) -> Vec<String> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut paths: Vec<String> = WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let uploads = entry.depth() == 1 && entry.file_name() == "uploads";
            !uploads && !entry.file_name().to_string_lossy().starts_with('.')
        })
        .flatten()
        .filter(|entry| entry.file_type().is_file() && markdown(entry.path()))
        .filter_map(|entry| {
            let relative = entry.path().strip_prefix(root).ok()?.to_str()?;
            Some(relative.replace(std::path::MAIN_SEPARATOR, "/"))
        })
        .collect();
    paths.sort();
    paths.truncate(limit);
    paths
}

fn markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown"))
}

/// The broken relative Markdown links of `document`, each with the one document of its root
/// that shares the missing file's name. `documents` are the root's documents; a link to a file
/// on disk that the dream does not read is not broken.
pub fn repairs(document: &DreamDocument, documents: &[&DreamDocument]) -> Vec<Repair> {
    let dir = Path::new(&document.path)
        .parent()
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let mut repairs = Vec::new();
    for link in links(&document.text) {
        let Some(resolved) = normalize(&dir.join(&link)) else {
            continue;
        };
        if !markdown(&resolved)
            || documents
                .iter()
                .any(|other| Path::new(&other.path) == resolved)
            || document.root_dir.join(&resolved).exists()
        {
            continue;
        }
        let name = resolved.file_name();
        let candidates: Vec<&&DreamDocument> = documents
            .iter()
            .filter(|other| Path::new(&other.path).file_name() == name)
            .collect();
        if let [candidate] = candidates.as_slice() {
            let target = relative(&dir, Path::new(&candidate.path));
            if !repairs.iter().any(|repair: &Repair| repair.link == link) {
                repairs.push(Repair { link, target });
            }
        }
    }
    repairs
}

/// Relative link destinations in Markdown `text`: `[label](destination)` without a scheme,
/// an absolute path or a bare anchor, with any anchor and title removed.
fn links(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find(')') else { break };
        let destination = rest[..end].split_whitespace().next().unwrap_or_default();
        let destination = destination.split('#').next().unwrap_or_default();
        if !destination.is_empty()
            && !destination.contains("://")
            && !destination.contains(':')
            && !destination.starts_with('/')
        {
            found.push(destination.to_owned());
        }
        rest = &rest[end..];
    }
    found
}

/// `path` with `.` and `..` resolved lexically; `None` when it leaves its root.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.iter().collect())
}

/// The relative link from a document in `dir` to `target`, both relative to one root.
fn relative(dir: &Path, target: &Path) -> String {
    let from: Vec<_> = dir.components().collect();
    let to: Vec<_> = target.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - common];
    parts.extend(
        to[common..]
            .iter()
            .map(|part| part.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}
