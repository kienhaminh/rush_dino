use rushdino_common::Result;
use sqlx::Row;

use super::{format, SpecStore};

struct ContextSpec {
    slug: String,
    title: String,
    number: i64,
    content: String,
    previous: Option<String>,
}

fn changed_sections(spec: &ContextSpec) -> Vec<String> {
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

impl SpecStore {
    pub(crate) async fn context(&self, project: &str) -> Result<String> {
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
        let specs: Vec<ContextSpec> = rows
            .into_iter()
            .map(|row| ContextSpec {
                slug: row.get("slug"),
                title: row.get("title"),
                number: row.get("number"),
                content: row.get("content"),
                previous: row.get("previous"),
            })
            .collect();
        if specs.is_empty() {
            return Ok(String::new());
        }
        let mut out = vec![
            "# Approved Project Specs".to_owned(),
            "Binding for this Project at this Epoch. Read the full file with `read` and change a Spec only through the `spec` tool.".to_owned(),
        ];
        for spec in specs {
            let mut lines = vec![format!(
                "### {} ({} r{})",
                spec.title, spec.slug, spec.number
            )];
            lines.extend(
                format::criteria_text(&spec.content)
                    .into_iter()
                    .map(|(_, text)| format!("- {text}")),
            );
            lines.extend(changed_sections(&spec));
            out.push(lines.join("\n"));
        }
        Ok(out.join("\n\n"))
    }
}
