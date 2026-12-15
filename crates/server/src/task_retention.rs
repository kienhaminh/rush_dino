use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

pub(crate) async fn run_once(pool: &SqlitePool, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    // Check eligibility in the delete itself so a concurrent reopen cannot be lost.
    // Deletion cascades to reviews, detaches children and can cancel dependency reminders.
    let deleted = sqlx::query(
        "DELETE FROM bot_tasks
         WHERE status = 'done'
           AND id IN (SELECT task_id FROM bot_task_confirmations
                      WHERE confirmed_by IS NOT NULL AND julianday(confirmed_at) <= julianday(?1, '-7 days'))
           AND id NOT IN (SELECT parent_id FROM bot_tasks WHERE parent_id IS NOT NULL)
           AND id NOT IN (SELECT task_id FROM document_reviews)
           AND NOT EXISTS (
               SELECT 1 FROM agent_messages
               WHERE (id = bot_tasks.last_message_id OR reply_to_message_id = bot_tasks.last_message_id)
                 AND state IN ('pending', 'processing'))
           AND NOT EXISTS (
               SELECT 1 FROM task_waits w
               WHERE (w.task_id = bot_tasks.id OR w.dependency_id = bot_tasks.id)
                 AND (w.state IN ('waiting', 'overdue') OR EXISTS (
                     SELECT 1 FROM agent_messages
                     WHERE id IN (w.wake_id, w.reminder_id) AND state IN ('pending', 'processing'))))",
    )
    .bind(now.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(deleted.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_done_cards_at_least_seven_days_past_confirmation_expire() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO bot_tasks(id,title,status,created_at,updated_at) VALUES
                ('old','old','done','2026-01-01','2026-01-01'),
                ('recent','recent','done','2026-01-01','2026-01-01'),
                ('manual','manual','done','2026-01-01','2026-01-01'),
                ('open','open','in_progress','2026-01-01','2026-01-01');
             INSERT OR REPLACE INTO bot_task_confirmations(task_id,confirmed_by,confirmed_at) VALUES
                ('old','manager','2026-02-01T09:00:00+09:00'),
                ('recent','manager','2026-02-01T00:00:01Z'),
                ('open','manager','2026-02-01T00:00:00Z');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let now = "2026-02-08T00:00:00Z".parse().unwrap();
        assert_eq!(run_once(&pool, now).await.unwrap(), 1);
        assert_eq!(run_once(&pool, now).await.unwrap(), 0);
        let remaining: Vec<String> = sqlx::query_scalar("SELECT id FROM bot_tasks ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(remaining, ["manual", "open", "recent"]);
    }

    #[tokio::test]
    async fn preserves_linked_cards_until_their_work_is_settled() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO bot_tasks(id,title,status,created_at,updated_at)
             SELECT value,value,'done','2026-01-01','2026-01-01'
             FROM json_each('[\"parent\",\"dependency\",\"review\",\"assignment\"]');
             INSERT OR REPLACE INTO bot_task_confirmations(task_id,confirmed_by,confirmed_at)
             SELECT id,'manager','2026-01-01T00:00:00Z' FROM bot_tasks;
             INSERT INTO bot_tasks(id,title,status,parent_id,created_at,updated_at)
             VALUES ('child','child','blocked','parent','2026-01-01','2026-01-01');
             INSERT INTO task_waits(task_id,owner,waiting_for,dependency_id,reason,state,created_at)
             VALUES ('child','bot','peer','dependency','proof','overdue','2026-01-01');
             INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at)
             VALUES ('msg','bot','peer','work','processing','2026-01-01');
             UPDATE bot_tasks SET last_message_id='msg' WHERE id='assignment';
             INSERT INTO spaces(id,name,path) VALUES ('s','space','/space');
             INSERT INTO knowledge_revisions(space_id,path,revision,content) VALUES ('s','file','v','text');
             INSERT INTO document_reviews(id,space_id,path,revision,task_id,requested_by,reviewer,status,created_at)
             VALUES ('r','s','file','v','review','bot','peer','approved','2026-01-01');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let now = "2026-02-08T00:00:00Z".parse().unwrap();
        assert_eq!(run_once(&pool, now).await.unwrap(), 0);
        sqlx::raw_sql(
            "UPDATE agent_messages SET state='processed' WHERE id='msg';
             UPDATE task_waits SET state='resumed' WHERE task_id='child';",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(run_once(&pool, now).await.unwrap(), 2);
    }
}
