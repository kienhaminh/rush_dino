//! Recover only committed deliveries from a turn interrupted before its normal final reply.
//! No model call, tool replay or notification to another bot is necessary.
use super::store::ResultFile;
use rushdino_common::{rich_content::source_link, AppError, Result};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

pub(crate) async fn run(pool: &SqlitePool) -> Result<()> {
    // The failed state is durable even if a second crash interrupted startup
    // before its diagnostic events were recorded.
    let pending: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT x.run_id,r.conversation_id
        FROM runtime_runs t JOIN context_result_receipts x ON x.run_id=t.id
        JOIN space_results r ON r.id=x.result_id JOIN conversations c ON c.id=r.conversation_id
        WHERE t.state='failed' AND t.reason=? AND c.archived_at IS NULL
        AND NOT EXISTS (SELECT 1 FROM context_result_recoveries d WHERE d.run_id=x.run_id AND d.conversation_id=r.conversation_id)",
    )
    .bind(rushdino_agent::runtime::RESTART_INTERRUPTED_REASON)
    .fetch_all(pool)
    .await?;
    for (run, chat) in pending {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let added = sqlx::query(
            "INSERT OR IGNORE INTO context_result_recoveries(run_id,conversation_id) VALUES (?,?)",
        )
        .bind(&run)
        .bind(&chat)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if added == 0 {
            continue;
        }
        let seen: Vec<String> = sqlx::query_scalar(
            "SELECT text FROM user_notifications WHERE run_id=? AND conversation_id=?",
        )
        .bind(&run)
        .bind(&chat)
        .fetch_all(&mut *tx)
        .await?;
        let rows = sqlx::query(
            "SELECT r.title,r.url,r.space_id,r.path,x.manifest_json,x.sources_json FROM context_result_receipts x
             JOIN space_results r ON r.id=x.result_id WHERE x.run_id=? AND r.conversation_id=? ORDER BY r.created_at,r.id",
        )
        .bind(&run)
        .bind(&chat)
        .fetch_all(&mut *tx)
        .await?;
        let mut outputs = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        for row in rows {
            let manifest: Vec<ResultFile> = serde_json::from_str(row.get("manifest_json"))
                .map_err(|e| AppError::Validation(e.to_string()))?;
            if manifest.is_empty() && row.get::<&str, _>("space_id") == super::PERSONAL_SPACE_ID {
                if let Some(path) = row
                    .get::<Option<String>, _>("path")
                    .filter(|p| p.starts_with("@local/"))
                {
                    let encoded = url::form_urlencoded::byte_serialize(path.as_bytes())
                        .collect::<String>()
                        .replace('+', "%20");
                    outputs.insert(
                        format!("rushdino://space/{}/{encoded}", super::PERSONAL_SPACE_ID),
                        path,
                    );
                }
            }
            for file in manifest {
                outputs.insert(format!("rushdino://source/{}", file.source_id), file.path);
            }
            if let Some(url) = row.get::<Option<String>, _>("url") {
                outputs.insert(url, row.get("title"));
            }
            let sources: Vec<(String, String)> = sqlx::query_as(
                "SELECT id,name FROM context_hub_sources WHERE conversation_id=? AND ready=1
                 AND id IN (SELECT value FROM json_each(?))",
            )
            .bind(&chat)
            .bind(row.get::<&str, _>("sources_json"))
            .fetch_all(&mut *tx)
            .await?;
            for (id, name) in sources {
                inputs.insert(format!("rushdino://source/{id}"), name);
            }
        }
        // A progress notification can already have exposed the same delivery.
        outputs.retain(|url, _| {
            !seen
                .iter()
                .any(|note| rushdino_common::rich_content::has_markdown_link(note, url))
        });
        if !outputs.is_empty() {
            let mut text = String::from("Files and links saved before the server restarted:");
            for (url, name) in outputs.into_iter().chain(inputs) {
                text.push_str("\n\n");
                text.push_str(&source_link(&name, &url));
            }
            let now = chrono::Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO messages(id,conversation_id,role,content,rich_content_encoding,created_at) VALUES (?,?, 'assistant',?,'markdown',?)")
                .bind(uuid::Uuid::new_v4().to_string()).bind(&chat).bind(text).bind(&now).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(now)
                .bind(chat)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}
