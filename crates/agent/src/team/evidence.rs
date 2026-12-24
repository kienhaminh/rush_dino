//! Completion evidence belongs to a card, independent of its transient activity log.
use rushdino_common::{error::RefusalKind, AppError, Result};
use sqlx::SqlitePool;
fn json_error(error: serde_json::Error) -> AppError {
    AppError::Agent(error.to_string())
}

pub async fn urls(pool: &sqlx::SqlitePool, id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT j.value FROM task_evidence e JOIN json_each(e.urls_json) j WHERE e.task_id=?",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

/// What a bot handed in with a card.
#[derive(sqlx::FromRow)]
pub(crate) struct HandedIn {
    pub summary: Option<String>,
    /// What it says it checked in the result, if it said so.
    pub checked: Option<String>,
    pub urls_json: String,
}

pub(crate) async fn handed_in(pool: &SqlitePool, id: &str) -> Result<Option<HandedIn>> {
    Ok(
        sqlx::query_as("SELECT summary, checked, urls_json FROM task_evidence WHERE task_id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

/// Sends a card back to the bot that closes it without a word on what it checked. Only once:
/// the next time it closes, and whoever reviews it sees that nothing was said.
pub(crate) async fn ask_for_check(pool: &SqlitePool, id: &str) -> Result<()> {
    let asked = sqlx::query(
        "UPDATE bot_tasks SET check_asked_at=? WHERE id=? AND check_asked_at IS NULL \
           AND status<>'completed'",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(id)
    .execute(pool)
    .await?;
    if asked.rows_affected() == 0 {
        return Ok(());
    }
    Err(AppError::Refused {
        kind: RefusalKind::Invalid,
        code: "not_checked",
        message:
            "Not closed yet: `checked` is missing. Test the result itself if you have not, in \
                  the way that fits the work (the skill verify-work has ways), and fix what fails. \
                  Then complete it again with what you checked, what came out and what you could \
                  not check."
                .into(),
    })
}

/// Keeps what the bot says it checked, in place of what it said of an earlier result.
pub(crate) async fn record_checked_in(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
    checked: Option<&str>,
) -> Result<()> {
    let known = sqlx::query("UPDATE task_evidence SET checked=? WHERE task_id=?")
        .bind(checked)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if known.rows_affected() == 0 && checked.is_some() {
        sqlx::query("INSERT INTO task_evidence(task_id,checked,recorded_at) VALUES(?,?,?)")
            .bind(id)
            .bind(checked)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(tx)
            .await?;
    }
    Ok(())
}

/// Evidence is a web link, or a file in a Space.
pub fn validate(urls: &[String]) -> Result<()> {
    if urls.len() > 32 || !urls.iter().all(|url| is_evidence(url)) {
        return Err(AppError::Validation(
            "Evidence takes up to 32 links: HTTP(S) without embedded credentials, or \
             rushdino://space/<space_id>/<url-encoded path>. Name other files and commits in the note."
                .into(),
        ));
    }
    Ok(())
}

fn is_evidence(url: &str) -> bool {
    url.len() <= 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && (rushdino_widgets::links::space_file(url).is_some()
            || reqwest::Url::parse(url).is_ok_and(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
            }))
}

pub async fn record(
    pool: &SqlitePool,
    id: &str,
    summary: Option<&str>,
    urls: &[String],
) -> Result<()> {
    validate(urls)?;
    if urls.is_empty() && summary.is_none() {
        return Ok(());
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    record_in(&mut tx, id, summary, urls).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn record_in(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
    summary: Option<&str>,
    urls: &[String],
) -> Result<()> {
    validate(urls)?;
    if urls.is_empty() && summary.is_none() {
        return Ok(());
    }
    let existing: Option<(String, String)> =
        sqlx::query_as("SELECT urls_json,merged_json FROM task_evidence WHERE task_id=?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (mut all, merged): (Vec<String>, Vec<String>) = match existing {
        Some((a, m)) => (
            serde_json::from_str(&a).map_err(json_error)?,
            serde_json::from_str(&m).map_err(json_error)?,
        ),
        None => Default::default(),
    };
    for url in urls {
        if !all.contains(url) {
            all.push(url.clone());
        }
    }
    if all.len() > 32 {
        return Err(AppError::Validation(
            "A card supports at most 32 evidence links.".into(),
        ));
    }
    let pending = all.iter().any(|u| {
        u.to_ascii_lowercase().contains("github.com/")
            && u.contains("/pull/")
            && !merged.contains(u)
    });
    let now = chrono::Utc::now().to_rfc3339();
    let changed = sqlx::query("INSERT INTO task_evidence(task_id,summary,urls_json,verification_pending,recorded_at)
       SELECT id,?,?,?,? FROM bot_tasks WHERE id=?
       ON CONFLICT(task_id) DO UPDATE SET summary=COALESCE(excluded.summary,task_evidence.summary),urls_json=excluded.urls_json,
       verification_pending=excluded.verification_pending,recorded_at=excluded.recorded_at")
       .bind(summary).bind(serde_json::to_string(&all).map_err(json_error)?).bind(pending).bind(&now).bind(id).execute(&mut *tx).await?;
    if changed.rows_affected() == 0 {
        return Err(AppError::NotFound("Task not found".into()));
    }
    let scope_row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT origin_group_id, origin_channel_id FROM bot_tasks WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (scope_kind, scope_id) = match scope_row {
        Some((Some(g), _)) if !g.is_empty() => (rushdino_context::ScopeKind::Group, g),
        Some((_, Some(c))) if !c.is_empty() => (rushdino_context::ScopeKind::Channel, c),
        _ => (rushdino_context::ScopeKind::Team, String::new()),
    };
    rushdino_context::sync_task_evidence_in(tx, id, &all, &merged, scope_kind, &scope_id, &now)
        .await?;
    Ok(())
}

/// A GitHub pull request link on a task that is not archived.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct LinkedPull {
    pub task_id: String,
    pub url: String,
    /// The task already records it as merged.
    pub merged: bool,
}

/// GitHub pull request links on tasks that are not archived, most recently updated task first.
pub async fn linked_pulls(pool: &SqlitePool, limit: u32) -> Result<Vec<LinkedPull>> {
    Ok(sqlx::query_as(
        "SELECT e.task_id AS task_id, j.value AS url,
            EXISTS (SELECT 1 FROM json_each(e.merged_json) m WHERE m.value = j.value) AS merged
         FROM task_evidence e
         JOIN bot_tasks t ON t.id = e.task_id
         JOIN json_each(e.urls_json) j
         WHERE t.archived_at IS NULL AND j.value LIKE 'https://github.com/%/pull/%'
         ORDER BY t.updated_at DESC, j.key
         LIMIT ?",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

pub async fn merged(pool: &SqlitePool, id: &str, url: &str) -> Result<()> {
    sqlx::query("UPDATE task_evidence SET merged_json=json_insert(merged_json,'$[#]',?1),
       verification_pending=EXISTS(SELECT 1 FROM json_each(urls_json) WHERE value LIKE '%github.com/%/pull/%'
           AND value<>?1 AND value NOT IN (SELECT value FROM json_each(merged_json)))
       WHERE task_id=?2 AND ?1 IN (SELECT value FROM json_each(urls_json))
           AND ?1 NOT IN (SELECT value FROM json_each(merged_json))")
        .bind(url).bind(id).execute(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn evidence_is_deduplicated_and_tracks_each_pr() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES ('t','Title',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)").execute(&pool).await.unwrap();
        let urls = [
            "https://github.com/a/b/pull/1",
            "https://github.com/a/b/pull/2",
        ]
        .map(str::to_owned);
        record(&pool, "t", Some("Result"), &urls).await.unwrap();
        record(&pool, "t", None, &urls).await.unwrap();
        for (i, url) in urls.iter().enumerate() {
            merged(&pool, "t", url).await.unwrap();
            let row:(String,i64,bool)=sqlx::query_as("SELECT summary,json_array_length(urls_json),verification_pending FROM task_evidence").fetch_one(&pool).await.unwrap();
            assert_eq!(row, ("Result".into(), 2, i == 0));
        }
        for (url, accepted) in [
            ("javascript:alert(1)", false),
            ("https://user:pass@example.com/a", false),
            ("src/report.rs", false),
            ("rushdino://space/personal/..%2Fsecret", false),
            ("rushdino://space/personal/reports%2FQ3%20plan.md", true),
        ] {
            assert_eq!(validate(&[url.into()]).is_ok(), accepted, "{url}");
        }
    }

    #[tokio::test]
    async fn linked_pulls_skip_archived_tasks_and_other_links() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        for (id, archived) in [("open", None), ("old", Some("2026-01-01T00:00:00Z"))] {
            sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at,archived_at) VALUES (?,'T',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,?)")
                .bind(id).bind(archived).execute(&pool).await.unwrap();
        }
        let pr = "https://github.com/a/b/pull/1".to_owned();
        let other = "https://example.com/report".to_owned();
        let second = "https://github.com/a/b/pull/3".to_owned();
        record(&pool, "open", None, &[pr.clone(), other, second.clone()])
            .await
            .unwrap();
        record(
            &pool,
            "old",
            None,
            &["https://github.com/a/b/pull/2".into()],
        )
        .await
        .unwrap();
        let first = LinkedPull {
            task_id: "open".into(),
            url: pr.clone(),
            merged: false,
        };
        assert_eq!(
            linked_pulls(&pool, 1).await.unwrap(),
            std::slice::from_ref(&first)
        );
        merged(&pool, "open", &pr).await.unwrap();
        assert_eq!(
            linked_pulls(&pool, 10).await.unwrap(),
            [
                LinkedPull {
                    merged: true,
                    ..first
                },
                LinkedPull {
                    task_id: "open".into(),
                    url: second,
                    merged: false
                },
            ]
        );
    }
}
