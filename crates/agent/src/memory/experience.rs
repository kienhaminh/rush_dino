//! Recall query over a bot's extracted personal lessons.
use rushdino_common::Result;
use sqlx::SqlitePool;

/// Search this bot's older untrusted lessons using literal query terms.
pub async fn search(
    pool: &SqlitePool,
    bot_id: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<String>> {
    let terms: Vec<String> = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .take(8)
        .map(|term| term.to_lowercase())
        .collect();
    if terms.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let mut sql = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT lesson FROM bot_personal_lessons WHERE bot_id=",
    );
    sql.push_bind(bot_id).push(" AND (");
    {
        let mut separated = sql.separated(" OR ");
        for term in terms {
            separated
                .push("instr(search_text, ")
                .push_bind_unseparated(term)
                .push_unseparated(") > 0");
        }
    }
    sql.push(") ORDER BY created_at DESC, rowid DESC LIMIT ")
        .push_bind(i64::try_from(limit.min(20)).unwrap_or(20));
    Ok(sql.build_query_scalar().fetch_all(pool).await?)
}
