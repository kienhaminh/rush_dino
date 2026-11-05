//! Host record identity metadata; these facts do not confer authority.

use std::sync::OnceLock;

use regex::Regex;
use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

const MAX_COMMAND_BYTES: usize = 65_536;
const MAX_IDS: usize = 16;
const MAX_TITLE_BYTES: i64 = 128;
const MAX_OUTPUT_BYTES: usize = 7_500;

pub(crate) async fn lookup(pool: &SqlitePool, command: &str) -> Result<Option<Value>> {
    static ID: OnceLock<Regex> = OnceLock::new();
    let id = ID.get_or_init(|| Regex::new(r"^(?:task_[0-9a-f]{32}|process_[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$").expect("constant ID pattern"));
    let end = (0..=command.len().min(MAX_COMMAND_BYTES))
        .rev()
        .find(|&n| command.is_char_boundary(n))
        .unwrap_or(0);
    let mut omitted = end < command.len();
    let end = if omitted {
        command[..end]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(0)
    } else {
        end
    };
    let mut ids = Vec::new();
    for token in
        command[..end].split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    {
        if id.is_match(token) && !ids.contains(&token) {
            if ids.len() == MAX_IDS {
                omitted = true;
                break;
            }
            ids.push(token);
        }
    }
    if ids.is_empty() && !omitted {
        return Ok(None);
    }
    let mut records = Vec::new();
    for id in ids {
        let row = if id.starts_with("task_") {
            sqlx::query("SELECT CASE WHEN length(CAST(t.title AS BLOB)) <= ? THEN t.title END AS title, t.state AS state, t.deleted_at AS deleted_at FROM tasks t JOIN operator o ON o.singleton=1 AND o.operator_id=t.owner_id WHERE t.task_id=?")
                .bind(MAX_TITLE_BYTES).bind(id).fetch_optional(pool).await?
        } else {
            sqlx::query("SELECT CASE WHEN json_type(r.definition_json, '$.name') = 'text' AND length(CAST(json_extract(r.definition_json, '$.name') AS BLOB)) <= ? THEN json_extract(r.definition_json, '$.name') END AS title, NULL AS state, p.deleted_at AS deleted_at FROM process_definitions p JOIN operator o ON o.singleton=1 AND o.operator_id=p.owner_id LEFT JOIN process_revisions r ON r.owner_id=p.owner_id AND r.process_id=p.id AND r.version=p.version WHERE p.id=?")
                .bind(MAX_TITLE_BYTES).bind(id).fetch_optional(pool).await?
        };
        let record = match row {
            None => json!({"id":id, "status":"unknown"}),
            Some(row) => {
                let title: Option<String> = row.try_get("title")?;
                let state: Option<String> = row.try_get("state")?;
                let deleted: Option<String> = row.try_get("deleted_at")?;
                json!({"id":id, "status":if title.is_some() { "known" } else { "identity_unavailable" }, "title":title, "state":state, "deleted":deleted.is_some()})
            }
        };
        records.push(record);
        if json!({"identity_only":true,"omitted":false,"records":records})
            .to_string()
            .len()
            > MAX_OUTPUT_BYTES
        {
            records.pop();
            omitted = true;
            break;
        }
    }
    Ok(Some(
        json!({"identity_only":true, "omitted":omitted, "records":records}),
    ))
}

#[cfg(test)]
#[path = "approval_record_facts_tests.rs"]
mod tests;
