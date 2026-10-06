use std::path::Path;

use rushdino_common::Result;
use sqlx::SqlitePool;

pub(crate) async fn snapshot(pool: &SqlitePool, home: &Path, project: &str) -> Result<String> {
    let linked: Vec<String> = sqlx::query_scalar(
        "SELECT path FROM project_folders WHERE project_id = ? ORDER BY created_at",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let specs = crate::specs::SpecStore::new(pool.clone(), home.to_path_buf())
        .context(project)
        .await?;
    let guidance = guidance(&crate::library::managed_dir(home, project), &linked);
    Ok(if specs.is_empty() {
        guidance
    } else {
        format!("{guidance}\n\n{specs}")
    })
}

fn guidance(managed: &Path, linked: &[String]) -> String {
    let mut out = vec![
        "# Project context".to_owned(),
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
         Project follows `spec-bootstrap`; resolved terms follow `project-glossary`; a Workflow that \
         implements a Spec follows `spec-verification`."
            .to_owned(),
    );
    out.join("\n")
}
