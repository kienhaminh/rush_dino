//! Upgrade the baseline profiles in the same transaction that retires bots.rules.
use std::collections::HashMap;

use pulldown_cmark::HeadingLevel;
use sqlx::{Row, SqliteConnection};

use crate::{
    bot_identity::{
        headings, humanize_agent_name, identity_markdown, instructions_body, valid_display_name,
        valid_team_role,
    },
    Result,
};

fn split_label(label: &str) -> Option<(&str, &str)> {
    let (name, title) = [" – ", " — ", " - ", " · ", " | ", ": "]
        .into_iter()
        .find_map(|sep| label.split_once(sep))?;
    let (name, title) = (name.trim(), title.trim());
    (valid_display_name(name) && valid_team_role(title) && !name.eq_ignore_ascii_case(title))
        .then_some((name, title))
}

fn merge_duties(body: &str, rules: &str) -> String {
    let rules = rules.trim();
    if rules.is_empty() || body == rules {
        return body.to_owned();
    }

    // Some users already keep responsibilities alongside other Markdown sections.
    // Merge inside that section. A quoted or fenced example is not a section.
    let is_duties = |level: HeadingLevel, title: &str| {
        level == HeadingLevel::H2 && title.eq_ignore_ascii_case("Responsibilities")
    };
    let mut sections = headings(body);
    if let Some((_, _, range)) = sections.find(|(level, title, _)| is_duties(*level, title)) {
        let end = sections
            .find(|(level, _, _)| *level <= HeadingLevel::H2)
            .map_or(body.len(), |(_, _, range)| range.start);
        let addition = match headings(rules).next() {
            Some((level, title, heading)) if heading.start == 0 && is_duties(level, title) => {
                rules[heading.end..].trim()
            }
            _ => rules,
        };
        if addition.is_empty() || body[range.end..end].trim() == addition {
            return body.to_owned();
        }
        let mut merged = body.to_owned();
        merged.insert_str(body[..end].trim_end().len(), &format!("\n\n{addition}"));
        return merged;
    }
    let duties = if rules.starts_with('#') {
        rules.to_owned()
    } else {
        format!("## Responsibilities\n\n{rules}")
    };
    if body.is_empty() {
        duties
    } else {
        format!("{body}\n\n{duties}")
    }
}

pub(super) async fn upgrade(conn: &mut SqliteConnection) -> Result<()> {
    let rows =
        sqlx::query("SELECT id, slug, display_name, team_role, system_prompt, rules FROM bots")
            .fetch_all(&mut *conn)
            .await?;
    // Reserve existing names AND proposed names up front so collisions never depend on row order.
    let mut counts = HashMap::new();
    for row in &rows {
        let label = row.get::<&str, _>("display_name").trim();
        let name = if label.is_empty() {
            humanize_agent_name(row.get("slug"))
        } else {
            split_label(label)
                .map_or(label, |(name, _)| name)
                .to_owned()
        };
        *counts.entry(name.to_lowercase()).or_insert(0usize) += 1;
    }
    for row in &rows {
        let slug: &str = row.get("slug");
        let old = row.get::<&str, _>("display_name").trim();
        let current = row.get::<Option<&str>, _>("team_role");
        let (name, role) = match split_label(old) {
            Some((name, title))
                if counts[&name.to_lowercase()] == 1
                    && current
                        .is_none_or(|saved| saved.trim().is_empty() || saved.trim() == title) =>
            {
                (name, Some(title))
            }
            _ => (old, current),
        };
        let label = if name.is_empty() {
            humanize_agent_name(slug)
        } else {
            name.to_owned()
        };
        let body = instructions_body(slug, Some(old), row.get("system_prompt"));
        let merged = merge_duties(
            body,
            row.get::<Option<&str>, _>("rules").unwrap_or_default(),
        );
        sqlx::query(
            "UPDATE bots SET display_name=?, team_role=?, system_prompt=?, rules=NULL WHERE id=?",
        )
        .bind(name)
        .bind(role)
        .bind(identity_markdown(&label, &merged))
        .bind(row.get::<&str, _>("id"))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}
