//! Pinned Documents: the Glossary, the operator's pins, and the criteria and
//! changed sections of every approved Spec, loaded at each Epoch boundary.
use std::path::{Path, PathBuf};

use chrono::Utc;
use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

use crate::specs::format;

/// Pinned Documents never exceed this; pinning or approving past it is refused.
pub const PINNED_TOKEN_CAP: usize = 8_000;

pub struct PinnedSpec {
    pub slug: String,
    pub title: String,
    pub number: i64,
    pub content: String,
    pub previous: Option<String>,
}

pub struct PinnedInputs {
    pub glossary: Option<String>,
    pub documents: Vec<(String, String)>,
    pub specs: Vec<PinnedSpec>,
}

pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn changed_sections(spec: &PinnedSpec) -> Vec<String> {
    let Some(previous) = &spec.previous else {
        return Vec::new();
    };
    let before = format::sections(previous);
    format::sections(&spec.content)
        .into_iter()
        .filter(|(heading, _)| heading != "acceptance criteria")
        .filter(|(heading, body)| {
            before
                .iter()
                .find(|(old, _)| old == heading)
                .is_none_or(|(_, old_body)| old_body != body)
        })
        .map(|(heading, body)| format!("#### {heading} (changed)\n{}", body.join("\n").trim()))
        .collect()
}

pub fn render(inputs: &PinnedInputs) -> String {
    if inputs.glossary.is_none() && inputs.documents.is_empty() && inputs.specs.is_empty() {
        return String::new();
    }
    let mut out = vec![
        "# Pinned Project Documents".to_owned(),
        "Binding for this Project. Specs bind at their approved revision; read the full \
         file with `read` and change a Spec only through the `spec` tool."
            .to_owned(),
    ];
    if let Some(glossary) = &inputs.glossary {
        out.push(format!("## Glossary\n{}", glossary.trim()));
    }
    for (path, content) in &inputs.documents {
        out.push(format!("## {path}\n{}", content.trim()));
    }
    if !inputs.specs.is_empty() {
        out.push("## Approved Specs".to_owned());
        for spec in &inputs.specs {
            let mut lines = vec![format!(
                "### {} ({} r{})",
                spec.title, spec.slug, spec.number
            )];
            lines.extend(
                format::criteria_text(&spec.content)
                    .into_iter()
                    .map(|(_, text)| format!("- {text}")),
            );
            lines.extend(changed_sections(spec));
            out.push(lines.join("\n"));
        }
    }
    out.join("\n\n")
}

/// How the PM works in a Project: where its Library lives and which skills
/// govern research, Specs and Plans.
pub fn workflow(managed: &Path, linked: &[String]) -> String {
    let mut out = vec![
        "# Project Workflow".to_owned(),
        "You are the PM of this Project. Its Library is the source of truth; Knowledge and \
         memory never override it."
            .to_owned(),
        format!(
            "- Managed folder `{}`: `glossary.md`, `specs/<slug>.md` (approved, read-only), \
             `specs/<slug>.draft.md`, `specs/retired/` (retired, read-only), `uploads/` \
             (operator uploads, read-only; `<name>.txt` holds each one's text), `decisions/`, \
             `research/`, `handoffs/`. Write Documents here.",
            managed.display()
        ),
    ];
    if !linked.is_empty() {
        let paths: Vec<String> = linked.iter().map(|p| format!("`{p}`")).collect();
        out.push(format!("- Linked folders: {}.", paths.join(", ")));
    }
    out.push(
        "Before acting on a request, follow the `library-research` skill. A request that is \
         unclear or conflicts with a Spec or Decision follows `spec-grilling`; one that changes a \
         Spec's goal, scope or criteria follows `spec-authoring`; generating Specs for the \
         Project follows `spec-bootstrap`; resolved terms follow `project-glossary`; a Plan that \
         implements a Spec follows `spec-verification`."
            .to_owned(),
    );
    out.join("\n")
}

pub fn check_cap(rendered: &str) -> Result<()> {
    let tokens = estimate_tokens(rendered);
    if tokens > PINNED_TOKEN_CAP {
        return Err(AppError::Conflict(format!(
            "Pinned Documents would take about {tokens} tokens, over the {PINNED_TOKEN_CAP} token \
             cap; unpin a Document or shorten the Glossary or Specs first"
        )));
    }
    Ok(())
}

pub struct Pins {
    pool: SqlitePool,
    home: PathBuf,
}

impl Pins {
    pub fn new(pool: SqlitePool, home: PathBuf) -> Self {
        Self { pool, home }
    }

    fn managed(&self, project: &str) -> PathBuf {
        super::managed_dir(&self.home, project)
    }

    pub async fn list(&self, project: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT path FROM library_pins WHERE project_id = ? ORDER BY pinned_at, path",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn inputs(&self, project: &str) -> Result<PinnedInputs> {
        let glossary = tokio::fs::read_to_string(self.managed(project).join("glossary.md"))
            .await
            .ok()
            .filter(|text| !text.trim().is_empty());
        let mut documents = Vec::new();
        for path in self.list(project).await? {
            match tokio::fs::read_to_string(&path).await {
                Ok(content) => documents.push((path, content)),
                Err(err) => tracing::warn!(project, path, "pinned document unreadable: {err}"),
            }
        }
        let rows = sqlx::query(
            "SELECT s.slug, s.title, r.number, r.content, \
                    (SELECT p.content FROM spec_revisions p WHERE p.spec_id = s.id \
                       AND p.number = r.number - 1) AS previous \
             FROM specs s JOIN spec_revisions r ON r.spec_id = s.id AND r.state = 'approved' \
             WHERE s.project_id = ? AND s.retired_at IS NULL ORDER BY s.slug",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await?;
        let specs = rows
            .into_iter()
            .map(|row| PinnedSpec {
                slug: row.get("slug"),
                title: row.get("title"),
                number: row.get("number"),
                content: row.get("content"),
                previous: row.get("previous"),
            })
            .collect();
        Ok(PinnedInputs {
            glossary,
            documents,
            specs,
        })
    }

    /// The Project's workflow followed by its Pinned Documents.
    pub async fn layer(&self, project: &str) -> Result<String> {
        let linked: Vec<String> = sqlx::query_scalar(
            "SELECT path FROM project_folders WHERE project_id = ? ORDER BY created_at",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await?;
        let pinned = render(&self.inputs(project).await?);
        let workflow = workflow(&self.managed(project), &linked);
        Ok(if pinned.is_empty() {
            workflow
        } else {
            format!("{workflow}\n\n{pinned}")
        })
    }

    /// Pins a Library file of `project`, refusing one outside its Library or
    /// one that would take the Pinned Documents past the cap.
    pub async fn pin(&self, project: &str, path: &str, roots: &[PathBuf]) -> Result<String> {
        let candidate = if Path::new(path).is_absolute() {
            PathBuf::from(path)
        } else {
            self.managed(project).join(path)
        };
        let resolved = super::canonical(&candidate);
        if !roots
            .iter()
            .any(|root| resolved.starts_with(super::canonical(root)))
        {
            return Err(AppError::Validation(format!(
                "{path} is not in this Project's Library"
            )));
        }
        let content = tokio::fs::read_to_string(&resolved).await.map_err(|e| {
            AppError::Validation(format!("{path} is not a readable text file: {e}"))
        })?;
        let stored = resolved.display().to_string();
        let mut inputs = self.inputs(project).await?;
        if !inputs.documents.iter().any(|(p, _)| *p == stored) {
            inputs.documents.push((stored.clone(), content));
        }
        check_cap(&render(&inputs))?;
        sqlx::query(
            "INSERT OR IGNORE INTO library_pins (project_id, path, pinned_at) VALUES (?, ?, ?)",
        )
        .bind(project)
        .bind(&stored)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(stored)
    }

    pub async fn unpin(&self, project: &str, path: &str) -> Result<bool> {
        Ok(
            sqlx::query("DELETE FROM library_pins WHERE project_id = ? AND path = ?")
                .bind(project)
                .bind(path)
                .execute(&self.pool)
                .await?
                .rows_affected()
                > 0,
        )
    }
}
