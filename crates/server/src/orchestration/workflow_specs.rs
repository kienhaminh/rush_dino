//! Admission of a Workflow's Spec bindings against the approved revisions.
use std::collections::BTreeSet;

use rushdino_agent::specs::{format, SpecStore};
use rushdino_common::{orchestration::WorkflowGraph, AppError, Result};
use sqlx::{Sqlite, SqlitePool, Transaction};

async fn project_of(pool: &SqlitePool, conversation: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
            .bind(conversation)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

/// Rebinds a scheduled copy to the current approved revisions, dropping
/// references to criteria they removed, then admits it.
pub(super) async fn admit_scheduled(
    pool: &SqlitePool,
    specs: &SpecStore,
    template: &str,
    conversation: &str,
    graph: &mut WorkflowGraph,
) -> Result<Option<String>> {
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
            .bind(template)
            .fetch_optional(pool)
            .await?;
    let project = match project {
        Some(project) => Some(project),
        None => project_of(pool, conversation).await?,
    };
    if let Some(project) = project.as_deref() {
        for spec in &mut graph.specs {
            let Some(current) = specs.approved(project, &spec.slug).await? else {
                continue;
            };
            let Some(number) = current.number.and_then(|n| u32::try_from(n).ok()) else {
                continue;
            };
            spec.revision = number;
            let criteria: BTreeSet<String> = current.criteria.into_iter().collect();
            spec.out_of_scope.retain(|id| criteria.contains(id));
            let prefix = format!("{}#", spec.slug);
            for node in &mut graph.nodes {
                node.covers.retain(|reference| {
                    reference
                        .strip_prefix(&prefix)
                        .is_none_or(|id| criteria.contains(id))
                });
            }
        }
    }
    admit_with_project(specs, project, graph).await
}

/// The Project of `conversation`, when the Workflow binds Specs.
pub(super) async fn admit(
    pool: &SqlitePool,
    specs: &SpecStore,
    conversation: &str,
    graph: &WorkflowGraph,
) -> Result<Option<String>> {
    let project = project_of(pool, conversation).await?;
    admit_with_project(specs, project, graph).await
}

/// Admits a Workflow against a trusted Project run's Project rather than a
/// conversation's optional Project binding.
pub(super) async fn admit_for_project(
    specs: &SpecStore,
    project: &str,
    graph: &WorkflowGraph,
) -> Result<Option<String>> {
    admit_with_project(specs, Some(project.to_owned()), graph).await
}

async fn admit_with_project(
    specs: &SpecStore,
    project: Option<String>,
    graph: &WorkflowGraph,
) -> Result<Option<String>> {
    if let Err(diagnostics) = rushdino_common::orchestration::validate_workflow_graph(graph) {
        let listed: Vec<String> = diagnostics
            .iter()
            .map(|d| format!("{} at {}", d.code, d.path))
            .collect();
        return Err(AppError::Validation(format!(
            "invalid_workflow_graph: {}",
            listed.join("; ")
        )));
    }
    if graph.specs.is_empty() {
        return Ok(project);
    }
    let project = project.ok_or_else(|| {
        AppError::Validation("a Workflow binds Specs only in a Project context".into())
    })?;
    let mut problems = Vec::new();
    for spec in &graph.specs {
        let Some(approved) = specs.approved(&project, &spec.slug).await? else {
            problems.push(format!(
                "spec {} has no approved revision or is retired",
                spec.slug
            ));
            continue;
        };
        let current = approved.number.unwrap_or(0);
        if current != i64::from(spec.revision) {
            problems.push(format!(
                "spec {} is approved at r{current}, not r{}; bind the Workflow to r{current}",
                spec.slug, spec.revision
            ));
            continue;
        }
        let criteria: BTreeSet<String> = format::criteria(&approved.content).into_iter().collect();
        let prefix = format!("{}#", spec.slug);
        let covered: BTreeSet<String> = graph
            .nodes
            .iter()
            .flat_map(|node| &node.covers)
            .filter_map(|reference| reference.strip_prefix(&prefix))
            .map(str::to_owned)
            .collect();
        let out: BTreeSet<String> = spec.out_of_scope.iter().cloned().collect();
        for unknown in covered.union(&out).filter(|id| !criteria.contains(*id)) {
            problems.push(format!("spec {} r{current} has no {unknown}", spec.slug));
        }
        let missing: Vec<&String> = criteria
            .iter()
            .filter(|id| !covered.contains(*id) && !out.contains(*id))
            .collect();
        if !missing.is_empty() {
            problems.push(format!(
                "spec {} r{current}: {} covered by no node and not listed in outOfScope",
                spec.slug,
                missing
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if problems.is_empty() {
        Ok(Some(project))
    } else {
        Err(AppError::Validation(format!(
            "the Workflow does not match its Specs: {}",
            problems.join("; ")
        )))
    }
}

/// The Verifier's criteria: the Workflow's own plus every bound Spec criterion
/// kept in scope, read from the revision the Workflow was admitted against.
pub(crate) async fn verifier_criteria(
    tx: &mut Transaction<'_, Sqlite>,
    work: &str,
    graph: &WorkflowGraph,
) -> Result<Vec<String>> {
    let mut out = graph.criteria.clone();
    for spec in &graph.specs {
        let content: Option<String> = sqlx::query_scalar(
            "SELECT r.content FROM spec_revisions r JOIN specs s ON s.id = r.spec_id \
             JOIN work_project_context pw ON pw.project_id = s.project_id \
             WHERE pw.work_id = ? AND s.slug = ? AND r.number = ?",
        )
        .bind(work)
        .bind(&spec.slug)
        .bind(i64::from(spec.revision))
        .fetch_optional(&mut **tx)
        .await?;
        let content = content.ok_or_else(|| {
            AppError::Conflict(format!("spec {} r{} is gone", spec.slug, spec.revision))
        })?;
        for (id, text) in format::criteria_text(&content) {
            if !spec.out_of_scope.contains(&id) {
                out.push(format!("Spec {} r{}: {text}", spec.slug, spec.revision));
            }
        }
    }
    Ok(out)
}

/// The `<slug>#AC-<n>` a Verifier criterion stands for, if it is a Spec's.
pub(crate) fn criterion_key(criterion: &str) -> Option<String> {
    let rest = criterion.strip_prefix("Spec ")?;
    let (slug, rest) = rest.split_once(' ')?;
    let (_, text) = rest.split_once(": ")?;
    let id = format::criteria_text(&format!("## Acceptance criteria\n- {text}\n"))
        .into_iter()
        .next()?
        .0;
    Some(format!("{slug}#{id}"))
}

/// Raises or repeats a Spec drift Issue for each failed Spec criterion.
pub(crate) async fn record_drift(
    tx: &mut Transaction<'_, Sqlite>,
    work: &str,
    failed: &[&String],
    output: &str,
) -> Result<()> {
    let keys: Vec<String> = failed.iter().filter_map(|c| criterion_key(c)).collect();
    if keys.is_empty() {
        return Ok(());
    }
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id = ?")
            .bind(work)
            .fetch_optional(&mut **tx)
            .await?;
    let now = chrono::Utc::now().to_rfc3339();
    for key in keys {
        let evidence = serde_json::json!({"workflowId": work, "verification": output}).to_string();
        sqlx::query(
            "INSERT INTO issues (id, project_id, kind, key, occurrences, last_evidence_json, \
             first_seen_at, last_seen_at) VALUES (?, ?, 'spec_drift', ?, 1, ?, ?, ?) \
             ON CONFLICT(project_id, kind, key) DO UPDATE SET occurrences = occurrences + 1, \
             last_evidence_json = excluded.last_evidence_json, last_seen_at = excluded.last_seen_at",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&project)
        .bind(&key)
        .bind(evidence)
        .bind(&now)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
