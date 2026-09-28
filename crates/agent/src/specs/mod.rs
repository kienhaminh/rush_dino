//! Specs: living Documents of a Project, changed only through revisions the
//! operator approves. The DB owns every revision; the managed folder holds
//! `specs/<slug>.md` (the approved revision), `specs/<slug>.draft.md`, and
//! `specs/retired/<slug>.md` once the operator retires the Spec.
pub mod format;

use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{AppError, Result};

use crate::library;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub id: String,
    pub number: Option<i64>,
    pub base_number: Option<i64>,
    pub state: String,
    pub content: String,
    pub criteria: Vec<String>,
    pub author: String,
    pub note: Option<String>,
    pub submitted_at: Option<String>,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecSummary {
    pub slug: String,
    pub title: String,
    pub current: Option<i64>,
    pub open_state: Option<String>,
    pub path: String,
    /// Spec drift occurrences across the Spec's criteria.
    pub drift: i64,
    pub retired_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drift {
    pub criterion: String,
    pub occurrences: i64,
    pub last_seen_at: String,
    pub last_evidence: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecDetail {
    pub slug: String,
    pub title: String,
    pub path: String,
    pub revisions: Vec<Revision>,
    pub drift: Vec<Drift>,
    /// The approved file differed from its revision and was rewritten.
    pub restored: bool,
    pub retired_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    RequestChanges,
    Reject,
}

impl Decision {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "approve" => Ok(Self::Approve),
            "request_changes" => Ok(Self::RequestChanges),
            "reject" => Ok(Self::Reject),
            other => Err(AppError::Validation(format!(
                "decision must be approve, request_changes or reject, not {other}"
            ))),
        }
    }
}

pub struct SpecStore {
    pool: SqlitePool,
    home: PathBuf,
}

const REVISION_COLUMNS: &str = "id, number, base_number, state, content, author, note, \
                                submitted_at, decided_by, decided_at, created_at";

fn hash(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

fn revision(row: &SqliteRow) -> Revision {
    let content: String = row.get("content");
    Revision {
        id: row.get("id"),
        number: row.get("number"),
        base_number: row.get("base_number"),
        state: row.get("state"),
        criteria: format::criteria(&content),
        content,
        author: row.get("author"),
        note: row.get("note"),
        submitted_at: row.get("submitted_at"),
        decided_by: row.get("decided_by"),
        decided_at: row.get("decided_at"),
        created_at: row.get("created_at"),
    }
}

pub fn validate_slug(slug: &str) -> Result<()> {
    let valid = !slug.is_empty()
        && slug.len() <= 64
        && slug.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "spec slug {slug:?} must be lowercase letters, digits and dashes"
        )))
    }
}

/// `path` is a Spec file an agent may not write: anything under a Project's
/// managed `specs/` folder except a draft.
pub fn protected(home: &Path, path: &Path) -> bool {
    let path = library::canonical(path);
    let Ok(relative) = path.strip_prefix(library::canonical(&home.join("projects"))) else {
        return false;
    };
    let parts: Vec<_> = relative.components().collect();
    parts.len() >= 4
        && parts[1].as_os_str() == "library"
        && parts[2].as_os_str() == "specs"
        && !path.to_string_lossy().ends_with(".draft.md")
}

impl SpecStore {
    pub fn new(pool: SqlitePool, home: PathBuf) -> Self {
        Self { pool, home }
    }

    fn dir(&self, project: &str) -> PathBuf {
        library::managed_dir(&self.home, project).join("specs")
    }

    fn approved_path(&self, project: &str, slug: &str) -> PathBuf {
        self.dir(project).join(format!("{slug}.md"))
    }

    fn draft_path(&self, project: &str, slug: &str) -> PathBuf {
        self.dir(project).join(format!("{slug}.draft.md"))
    }

    fn retired_path(&self, project: &str, slug: &str) -> PathBuf {
        self.dir(project).join("retired").join(format!("{slug}.md"))
    }

    fn file_path(&self, project: &str, slug: &str, retired: bool) -> PathBuf {
        if retired {
            self.retired_path(project, slug)
        } else {
            self.approved_path(project, slug)
        }
    }

    async fn spec_row(&self, project: &str, slug: &str) -> Result<Option<SpecRow>> {
        Ok(sqlx::query_as(
            "SELECT id, title, retired_at FROM specs WHERE project_id = ? AND slug = ?",
        )
        .bind(project)
        .bind(slug)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn require_spec(&self, project: &str, slug: &str) -> Result<SpecRow> {
        self.spec_row(project, slug)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("spec {slug} not found")))
    }

    /// A Spec that can still change: known and not retired.
    async fn require_live(&self, project: &str, slug: &str) -> Result<(String, String)> {
        let (id, title, retired_at) = self.require_spec(project, slug).await?;
        if retired_at.is_some() {
            return Err(AppError::Conflict(format!(
                "spec {slug} is retired; the operator reinstates it before it can change"
            )));
        }
        Ok((id, title))
    }

    pub async fn list(&self, project: &str) -> Result<Vec<SpecSummary>> {
        let rows = sqlx::query(
            "SELECT s.slug, s.title, \
                    (SELECT number FROM spec_revisions WHERE spec_id = s.id AND state = 'approved') AS current, \
                    (SELECT state FROM spec_revisions WHERE spec_id = s.id AND state IN ('draft', 'submitted')) AS open_state, \
                    (SELECT COALESCE(SUM(occurrences), 0) FROM issues WHERE project_id = s.project_id \
                       AND kind = 'spec_drift' AND key LIKE s.slug || '#%') AS drift, s.retired_at \
             FROM specs s WHERE s.project_id = ? ORDER BY s.slug",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let slug: String = row.get("slug");
                let retired_at: Option<String> = row.get("retired_at");
                SpecSummary {
                    path: self
                        .file_path(project, &slug, retired_at.is_some())
                        .display()
                        .to_string(),
                    slug,
                    title: row.get("title"),
                    current: row.get("current"),
                    open_state: row.get("open_state"),
                    drift: row.get("drift"),
                    retired_at,
                }
            })
            .collect())
    }

    /// The approved revision of `slug`, unless it has none or is retired.
    pub async fn approved(&self, project: &str, slug: &str) -> Result<Option<Revision>> {
        let row = sqlx::query(
            "SELECT r.id, r.number, r.base_number, r.state, r.content, r.author, r.note, \
             r.submitted_at, r.decided_by, r.decided_at, r.created_at \
             FROM spec_revisions r JOIN specs s ON s.id = r.spec_id \
             WHERE s.project_id = ? AND s.slug = ? AND r.state = 'approved' \
             AND s.retired_at IS NULL",
        )
        .bind(project)
        .bind(slug)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(revision))
    }

    /// Every revision, newest first; the approved file is restored from the
    /// DB when it was changed or removed on disk.
    pub async fn detail(&self, project: &str, slug: &str) -> Result<SpecDetail> {
        let (id, title, retired_at) = self.require_spec(project, slug).await?;
        let file = self.file_path(project, slug, retired_at.is_some());
        let rows = sqlx::query(&format!(
            "SELECT {REVISION_COLUMNS} FROM spec_revisions WHERE spec_id = ? \
             ORDER BY created_at DESC, number DESC"
        ))
        .bind(&id)
        .fetch_all(&self.pool)
        .await?;
        let mut revisions: Vec<Revision> = rows.iter().map(revision).collect();
        let draft_path = self.draft_path(project, slug);
        for open in revisions.iter_mut().filter(|r| r.state == "draft") {
            if let Ok(content) = tokio::fs::read_to_string(&draft_path).await {
                open.criteria = format::criteria(&content);
                open.content = content;
            }
        }
        let mut restored = false;
        if let Some(current) = revisions.iter().find(|r| r.state == "approved") {
            let on_disk = tokio::fs::read_to_string(&file).await.ok();
            if on_disk.as_deref().map(hash) != Some(hash(&current.content)) {
                write_file(&file, &current.content).await?;
                tracing::warn!(
                    project,
                    slug,
                    "approved spec file differed from its revision; restored"
                );
                restored = true;
            }
        }
        let drift = sqlx::query(
            "SELECT key, occurrences, last_seen_at, last_evidence_json FROM issues \
             WHERE project_id = ? AND kind = 'spec_drift' AND key LIKE ? ORDER BY key",
        )
        .bind(project)
        .bind(format!("{slug}#%"))
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| Drift {
            criterion: row
                .get::<String, _>("key")
                .split_once('#')
                .map(|(_, id)| id.to_owned())
                .unwrap_or_default(),
            occurrences: row.get("occurrences"),
            last_seen_at: row.get("last_seen_at"),
            last_evidence: serde_json::from_str(&row.get::<String, _>("last_evidence_json"))
                .unwrap_or_default(),
        })
        .collect();
        Ok(SpecDetail {
            slug: slug.to_owned(),
            title,
            path: file.display().to_string(),
            revisions,
            drift,
            restored,
            retired_at,
        })
    }

    /// Opens a draft, or replaces the open one's content and returns it to draft.
    pub async fn draft(
        &self,
        project: &str,
        slug: &str,
        title: Option<&str>,
        content: &str,
        author: &str,
    ) -> Result<Revision> {
        validate_slug(slug)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let spec_id = match sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT id, retired_at FROM specs WHERE project_id = ? AND slug = ?",
        )
        .bind(project)
        .bind(slug)
        .fetch_optional(&mut *tx)
        .await?
        {
            Some((_, Some(_))) => {
                return Err(AppError::Conflict(format!(
                    "spec {slug} is retired; the operator reinstates it before it can change"
                )))
            }
            Some((id, None)) => {
                if let Some(title) = title {
                    sqlx::query("UPDATE specs SET title = ? WHERE id = ?")
                        .bind(title)
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                }
                id
            }
            None => {
                let title = title
                    .ok_or_else(|| AppError::Validation("a new spec needs a title".to_owned()))?;
                let id = uuid::Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO specs (id, project_id, slug, title, created_at) VALUES (?, ?, ?, ?, ?)",
                )
                .bind(&id)
                .bind(project)
                .bind(slug)
                .bind(title)
                .bind(now())
                .execute(&mut *tx)
                .await?;
                id
            }
        };
        let open: Option<String> = sqlx::query_scalar(
            "SELECT id FROM spec_revisions WHERE spec_id = ? AND state IN ('draft', 'submitted')",
        )
        .bind(&spec_id)
        .fetch_optional(&mut *tx)
        .await?;
        let revision_id = match open {
            Some(id) => {
                sqlx::query(
                    "UPDATE spec_revisions SET state = 'draft', content = ?, content_hash = ?, \
                     submitted_at = NULL WHERE id = ?",
                )
                .bind(content)
                .bind(hash(content))
                .bind(&id)
                .execute(&mut *tx)
                .await?;
                id
            }
            None => {
                let base: Option<i64> = sqlx::query_scalar(
                    "SELECT number FROM spec_revisions WHERE spec_id = ? AND state = 'approved'",
                )
                .bind(&spec_id)
                .fetch_optional(&mut *tx)
                .await?;
                let id = uuid::Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO spec_revisions (id, spec_id, base_number, state, content, content_hash, \
                     author, created_at) VALUES (?, ?, ?, 'draft', ?, ?, ?, ?)",
                )
                .bind(&id)
                .bind(&spec_id)
                .bind(base)
                .bind(content)
                .bind(hash(content))
                .bind(author)
                .bind(now())
                .execute(&mut *tx)
                .await?;
                id
            }
        };
        write_file(&self.draft_path(project, slug), content).await?;
        tx.commit().await?;
        self.revision(&revision_id).await
    }

    async fn revision(&self, id: &str) -> Result<Revision> {
        let row = sqlx::query(&format!(
            "SELECT {REVISION_COLUMNS} FROM spec_revisions WHERE id = ?"
        ))
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        Ok(revision(&row))
    }

    /// Submits the open draft, as it stands on disk, for the operator's approval.
    pub async fn submit(&self, project: &str, slug: &str) -> Result<Revision> {
        let (spec_id, _) = self.require_live(project, slug).await?;
        let id: String = sqlx::query_scalar(
            "SELECT id FROM spec_revisions WHERE spec_id = ? AND state = 'draft'",
        )
        .bind(&spec_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::Conflict(format!("spec {slug} has no open draft to submit")))?;
        let content = tokio::fs::read_to_string(self.draft_path(project, slug))
            .await
            .map_err(|e| {
                AppError::Conflict(format!("the draft file of spec {slug} is unreadable: {e}"))
            })?;
        format::validate(&content)?;
        sqlx::query(
            "UPDATE spec_revisions SET state = 'submitted', content = ?, content_hash = ?, \
             submitted_at = ?, note = NULL WHERE id = ?",
        )
        .bind(&content)
        .bind(hash(&content))
        .bind(now())
        .bind(&id)
        .execute(&self.pool)
        .await?;
        self.revision(&id).await
    }

    /// Refuses an approval that would take the Pinned Documents past the cap.
    async fn check_pinned_cap(
        &self,
        project: &str,
        slug: &str,
        title: &str,
        revision_id: &str,
    ) -> Result<()> {
        let content: Option<String> =
            sqlx::query_scalar("SELECT content FROM spec_revisions WHERE id = ?")
                .bind(revision_id)
                .fetch_optional(&self.pool)
                .await?;
        let Some(content) = content else {
            return Ok(());
        };
        let pins = library::pins::Pins::new(self.pool.clone(), self.home.clone());
        let mut inputs = pins.inputs(project).await?;
        let previous = inputs
            .specs
            .iter()
            .position(|spec| spec.slug == slug)
            .map(|index| inputs.specs.remove(index));
        let spec = library::pins::PinnedSpec {
            slug: slug.to_owned(),
            title: title.to_owned(),
            number: previous.as_ref().map_or(1, |spec| spec.number + 1),
            previous: previous.map(|spec| spec.content),
            content,
        };
        check_with(inputs, spec)
    }

    pub async fn decide(
        &self,
        project: &str,
        slug: &str,
        revision_id: &str,
        decision: Decision,
        note: Option<&str>,
        operator: &str,
    ) -> Result<Revision> {
        let (spec_id, title) = self.require_live(project, slug).await?;
        if decision == Decision::Approve {
            self.check_pinned_cap(project, slug, &title, revision_id)
                .await?;
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT state, base_number, content FROM spec_revisions WHERE id = ? AND spec_id = ?",
        )
        .bind(revision_id)
        .bind(&spec_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("revision {revision_id} not found")))?;
        let state: String = row.get("state");
        if state != "submitted" {
            return Err(AppError::Conflict(format!(
                "revision {revision_id} is {state}; only a submitted revision can be decided"
            )));
        }
        let base: Option<i64> = row.get("base_number");
        let content: String = row.get("content");
        let decided = now();
        match decision {
            Decision::Approve => {
                let current: Option<i64> = sqlx::query_scalar(
                    "SELECT number FROM spec_revisions WHERE spec_id = ? AND state = 'approved'",
                )
                .bind(&spec_id)
                .fetch_optional(&mut *tx)
                .await?;
                if current != base {
                    return Err(AppError::Conflict(format!(
                        "revision {revision_id} was drafted on r{} but r{} is now approved; \
                         redraft it on the current revision",
                        base.unwrap_or(0),
                        current.unwrap_or(0)
                    )));
                }
                format::validate(&content)?;
                sqlx::query(
                    "UPDATE spec_revisions SET state = 'superseded' WHERE spec_id = ? AND state = 'approved'",
                )
                .bind(&spec_id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "UPDATE spec_revisions SET state = 'approved', number = ?, note = ?, \
                     decided_by = ?, decided_at = ? WHERE id = ?",
                )
                .bind(current.unwrap_or(0) + 1)
                .bind(note)
                .bind(operator)
                .bind(&decided)
                .bind(revision_id)
                .execute(&mut *tx)
                .await?;
                write_file(&self.approved_path(project, slug), &content).await?;
                remove_file(&self.draft_path(project, slug)).await?;
            }
            Decision::RequestChanges => {
                sqlx::query(
                    "UPDATE spec_revisions SET state = 'draft', submitted_at = NULL, note = ?, \
                     decided_by = ?, decided_at = ? WHERE id = ?",
                )
                .bind(note)
                .bind(operator)
                .bind(&decided)
                .bind(revision_id)
                .execute(&mut *tx)
                .await?;
                write_file(&self.draft_path(project, slug), &content).await?;
            }
            Decision::Reject => {
                sqlx::query(
                    "UPDATE spec_revisions SET state = 'rejected', note = ?, decided_by = ?, \
                     decided_at = ? WHERE id = ?",
                )
                .bind(note)
                .bind(operator)
                .bind(&decided)
                .bind(revision_id)
                .execute(&mut *tx)
                .await?;
                remove_file(&self.draft_path(project, slug)).await?;
            }
        }
        tx.commit().await?;
        self.revision(revision_id).await
    }

    /// Retires a Spec whose area is gone: an open draft is rejected with it,
    /// its approved file moves under `specs/retired/`, and it stops being
    /// pinned or bindable. A revision awaiting approval is decided first.
    pub async fn retire(&self, project: &str, slug: &str, operator: &str) -> Result<SpecDetail> {
        let (spec_id, _) = self.require_live(project, slug).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let submitted: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM spec_revisions WHERE spec_id = ? AND state = 'submitted')",
        )
        .bind(&spec_id)
        .fetch_one(&mut *tx)
        .await?;
        if submitted {
            return Err(AppError::Conflict(format!(
                "spec {slug} has a revision awaiting approval; decide it before retiring the Spec"
            )));
        }
        let now = now();
        sqlx::query(
            "UPDATE spec_revisions SET state = 'rejected', note = 'Spec retired', decided_by = ?, \
             decided_at = ? WHERE spec_id = ? AND state = 'draft'",
        )
        .bind(operator)
        .bind(&now)
        .bind(&spec_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE specs SET retired_at = ? WHERE id = ?")
            .bind(&now)
            .bind(&spec_id)
            .execute(&mut *tx)
            .await?;
        let content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM spec_revisions WHERE spec_id = ? AND state = 'approved'",
        )
        .bind(&spec_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(content) = &content {
            write_file(&self.retired_path(project, slug), content).await?;
        }
        remove_file(&self.approved_path(project, slug)).await?;
        remove_file(&self.draft_path(project, slug)).await?;
        tx.commit().await?;
        self.detail(project, slug).await
    }

    /// Returns a retired Spec to binding, refusing when its pinned criteria
    /// would take the Pinned Documents past the cap.
    pub async fn reinstate(&self, project: &str, slug: &str) -> Result<SpecDetail> {
        let (spec_id, title, retired_at) = self.require_spec(project, slug).await?;
        if retired_at.is_none() {
            return Err(AppError::Conflict(format!("spec {slug} is not retired")));
        }
        let current = sqlx::query_as::<_, (i64, String, Option<String>)>(
            "SELECT r.number, r.content, \
                    (SELECT p.content FROM spec_revisions p WHERE p.spec_id = r.spec_id \
                       AND p.number = r.number - 1) \
             FROM spec_revisions r WHERE r.spec_id = ? AND r.state = 'approved'",
        )
        .bind(&spec_id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some((number, content, previous)) = &current {
            let pins = library::pins::Pins::new(self.pool.clone(), self.home.clone());
            let spec = library::pins::PinnedSpec {
                slug: slug.to_owned(),
                title: title.clone(),
                number: *number,
                content: content.clone(),
                previous: previous.clone(),
            };
            check_with(pins.inputs(project).await?, spec)?;
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE specs SET retired_at = NULL WHERE id = ?")
            .bind(&spec_id)
            .execute(&mut *tx)
            .await?;
        if let Some((_, content, _)) = &current {
            write_file(&self.approved_path(project, slug), content).await?;
        }
        remove_file(&self.retired_path(project, slug)).await?;
        tx.commit().await?;
        self.detail(project, slug).await
    }
}

type SpecRow = (String, String, Option<String>);

/// Refuses `spec` joining the Pinned Documents in `inputs` past the cap.
fn check_with(
    mut inputs: library::pins::PinnedInputs,
    spec: library::pins::PinnedSpec,
) -> Result<()> {
    inputs.specs.retain(|pinned| pinned.slug != spec.slug);
    inputs.specs.push(spec);
    inputs.specs.sort_by(|a, b| a.slug.cmp(&b.slug));
    library::pins::check_cap(&library::pins::render(&inputs))
}

async fn write_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(path, content).await?;
    Ok(())
}

async fn remove_file(path: &Path) -> Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
