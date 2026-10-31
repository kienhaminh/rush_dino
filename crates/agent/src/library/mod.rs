//! A Project's Library: its managed folder plus its linked folders, indexed
//! with FTS5 and refreshed on every search.
pub mod documents;
pub mod housekeeping;
mod index;
pub mod uploads;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_common::{jev::JevClient, Result};

use crate::project_scope::ProjectScope;

/// The folders from the runtime home down to a Project's managed folder.
pub fn managed_parts(project_id: &str) -> [&str; 3] {
    ["projects", project_id, "library"]
}

/// The folder of a Project's Library that RushDino manages.
pub fn managed_dir(home: &Path, project_id: &str) -> PathBuf {
    managed_parts(project_id)
        .iter()
        .fold(home.to_path_buf(), |path, part| path.join(part))
}

#[derive(Debug, Clone)]
pub struct Root {
    pub project_id: String,
    /// `managed`, or the linked folder's id.
    pub name: String,
    pub display_name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub project_id: String,
    pub path: String,
    pub root: String,
    pub snippet: String,
    /// Why a Project dream marked the document outdated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outdated: Option<String>,
    /// Broken links in the document and the documents they mean.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repaired_links: Vec<RepairedLink>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepairedLink {
    pub link: String,
    pub target: String,
}

pub struct Library {
    pool: SqlitePool,
    home: PathBuf,
    jev: Option<Arc<JevClient>>,
}

impl Library {
    pub fn new(pool: SqlitePool, home: PathBuf, jev: Option<Arc<JevClient>>) -> Self {
        Self { pool, home, jev }
    }

    pub fn managed_dir(&self, project_id: &str) -> PathBuf {
        managed_dir(&self.home, project_id)
    }

    /// The folders the user linked to the Project, without its managed one.
    pub async fn linked_folders(&self, project_id: &str) -> Result<Vec<PathBuf>> {
        Ok(self
            .roots(project_id)
            .await?
            .into_iter()
            .filter(|root| root.name != "managed")
            .map(|root| root.path)
            .collect())
    }

    pub async fn roots(&self, project_id: &str) -> Result<Vec<Root>> {
        let mut roots = vec![Root {
            project_id: project_id.to_owned(),
            name: "managed".to_owned(),
            display_name: "managed".to_owned(),
            path: self.managed_dir(project_id),
        }];
        let rows = sqlx::query(
            "SELECT id, path, name FROM project_folders WHERE project_id = ? ORDER BY created_at",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            roots.push(Root {
                project_id: project_id.to_owned(),
                name: row.try_get("id")?,
                display_name: row.try_get("name")?,
                path: PathBuf::from(row.try_get::<String, _>("path")?),
            });
        }
        Ok(roots)
    }

    /// Refreshes only bounded Markdown documents in linked roots.
    pub async fn refresh_documents(&self, project_id: &str) -> Result<()> {
        let mut remaining_bytes = 32 * 1024 * 1024;
        let mut remaining_files = 2_000usize;
        for root in self
            .roots(project_id)
            .await?
            .into_iter()
            .filter(|root| root.name != "managed")
        {
            let (indexed_files, indexed_bytes) =
                index::refresh_markdown(&self.pool, &root, remaining_files, remaining_bytes)
                    .await?;
            remaining_files = remaining_files.saturating_sub(indexed_files);
            remaining_bytes = remaining_bytes.saturating_sub(indexed_bytes);
            if remaining_bytes == 0 || remaining_files == 0 {
                tracing::warn!(
                    project_id,
                    "Project Library Markdown indexing reached its bounded listing limit"
                );
                break;
            }
        }
        Ok(())
    }

    /// Projects `scope` may search: its own, or every Project for Main.
    /// Searches the index as it stands, without rescanning folders: cheap enough to run on every
    /// turn for a recall hint, at the cost of missing edits since the last full search.
    pub(crate) async fn search_indexed(
        &self,
        scope: &ProjectScope,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        let projects = self.visible_projects(scope).await?;
        index::search(&self.pool, &projects, query, limit).await
    }

    /// The name of Project `id`, if it exists.
    pub async fn project_name(&self, id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?)
    }

    async fn visible_projects(&self, scope: &ProjectScope) -> Result<Vec<String>> {
        match scope {
            ProjectScope::Project(id) => Ok(vec![id.clone()]),
            ProjectScope::Main => Ok(sqlx::query_scalar("SELECT id FROM projects ORDER BY id")
                .fetch_all(&self.pool)
                .await?),
        }
    }

    pub async fn search(
        &self,
        scope: &ProjectScope,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        let projects = self.visible_projects(scope).await?;
        for project in &projects {
            for root in self.roots(project).await? {
                index::refresh(&self.pool, &root).await?;
            }
        }
        let mut hits = index::search(&self.pool, &projects, query, limit * 3).await?;
        if let Some(jev) = &self.jev {
            let texts: Vec<String> = hits
                .iter()
                .map(|hit| format!("{}\n{}", hit.path, hit.snippet))
                .collect();
            match jev.rank(query, &texts).await {
                Ok(scores) if scores.len() == hits.len() => {
                    let mut ranked: Vec<_> = scores.into_iter().zip(hits).collect();
                    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                    hits = ranked.into_iter().map(|(_, hit)| hit).collect();
                }
                Ok(_) => tracing::warn!("Jev library ranking returned a wrong score count"),
                Err(err) => tracing::warn!("Jev library ranking failed: {err}"),
            }
        }
        hits.truncate(limit);
        self.annotate(&mut hits).await?;
        Ok(hits)
    }

    /// Adds the outdated marks and link repairs that stand on each hit's document.
    async fn annotate(&self, hits: &mut [Hit]) -> Result<()> {
        let mut projects: Vec<&str> = hits.iter().map(|hit| hit.project_id.as_str()).collect();
        projects.sort_unstable();
        projects.dedup();
        let mut marks = Vec::new();
        for project in projects {
            let roots = self.roots(project).await?;
            for mark in self.marks(project).await? {
                if let Some(root) = roots.iter().find(|root| root.name == mark.root) {
                    marks.push((project.to_owned(), root.path.join(&mark.path), mark));
                }
            }
        }
        for hit in hits.iter_mut() {
            for (_, _, mark) in marks.iter().filter(|(project, path, mark)| {
                *project == hit.project_id && mark.root == hit.root && Path::new(&hit.path) == path
            }) {
                match (mark.kind.as_str(), &mark.link, &mark.target) {
                    ("outdated", ..) => {
                        hit.outdated = Some(mark.reason.clone().unwrap_or_default());
                    }
                    ("link", Some(link), Some(target)) => hit.repaired_links.push(RepairedLink {
                        link: link.clone(),
                        target: target.clone(),
                    }),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Another Project whose Library `path` reaches: `path` lies inside one of
    /// its roots, or, when `recursive`, contains one. Roots also inside the
    /// scope's own roots are shared, not foreign.
    pub async fn foreign_owner(
        &self,
        scope: &ProjectScope,
        path: &Path,
        recursive: bool,
    ) -> Result<Option<String>> {
        let ProjectScope::Project(own) = scope else {
            return Ok(None);
        };
        let path = canonical(path);
        let own_roots: Vec<PathBuf> = self
            .roots(own)
            .await?
            .iter()
            .map(|root| canonical(&root.path))
            .collect();
        let owned = |candidate: &Path| own_roots.iter().any(|root| candidate.starts_with(root));
        let projects: Vec<String> = sqlx::query_scalar("SELECT id FROM projects WHERE id != ?")
            .bind(own)
            .fetch_all(&self.pool)
            .await?;
        for project in projects {
            for root in self.roots(&project).await? {
                let root = canonical(&root.path);
                let inside = path.starts_with(&root) && !owned(&path);
                let covers = recursive && root.exists() && root.starts_with(&path) && !owned(&root);
                if inside || covers {
                    return Ok(Some(project));
                }
            }
        }
        Ok(None)
    }
}

/// Whether `name` names `folder` on a file system that folds Unicode case,
/// as APFS does (`ſpecs` is `specs`).
pub(crate) fn names_folder(name: &std::ffi::OsStr, folder: &str) -> bool {
    name.to_str().is_some_and(|name| {
        name.chars()
            .flat_map(char::to_uppercase)
            .flat_map(char::to_lowercase)
            .eq(folder.chars())
    })
}

/// `path` with its longest existing ancestor resolved.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if let Ok(resolved) = std::fs::canonicalize(ancestor) {
            let rest = path.strip_prefix(ancestor).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                resolved
            } else {
                resolved.join(rest)
            };
        }
    }
    path.to_path_buf()
}
