//! Revisions actually presented to a bot. Content itself is never persisted here.
use sqlx::SqlitePool;

pub(crate) async fn record(
    pool: &SqlitePool,
    agent: &str,
    kind: &str,
    subject: &str,
    version: &str,
) {
    let Some(trace) = crate::tracing::scope::current() else {
        return;
    };

    if let Err(error) = insert(pool, &trace.trace_id, agent, kind, subject, version).await {
        tracing::warn!(%error, "could not record dream exposure");
    }
}

async fn insert(
    pool: &SqlitePool,
    trace: &str,
    agent: &str,
    kind: &str,
    subject: &str,
    version: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO dream_exposures(trace_id,agent_id,kind,subject,version) VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING")
        .bind(trace).bind(agent).bind(kind).bind(subject).bind(version)
        .execute(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_contract::Tool;
    use std::sync::Arc;

    #[tokio::test]
    async fn records_only_returned_guidance_and_loaded_skill_revisions() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope,target) VALUES ('g','guidance','deploy','advice','global','positive','Check deploy logs','active','now','now','general','main'), ('hidden','guidance','deploy','advice','global','positive','Check deploy secrets','active','now','now','general','agent:other')")
            .execute(pool.as_ref()).await.unwrap();
        let trace = crate::tracing::TraceContext::new(
            crate::tracing::TraceStore::new(pool.clone(), vec![], 2000, 32),
            "trace",
            None,
            "test",
            "test",
            "test",
            None,
        );
        let dir = tempfile::tempdir().unwrap();
        let skills_dir = dir.path().join("skills");
        std::fs::create_dir_all(skills_dir.join("writing")).unwrap();
        let bytes = b"---\nname: writing\ndescription: Writing helper\n---\nWrite well.\n";
        std::fs::write(skills_dir.join("writing/SKILL.md"), bytes).unwrap();
        let skills = Arc::new(crate::skill_manager::SkillManager::new(skills_dir));
        let loader = crate::tools::skills::SkillsTool::new(skills).with_pool(pool.clone());
        let context = crate::runtime_context::ToolExecutionContext {
            actor_id: rushdino_common::bot_identity::main_id(&pool).await.unwrap(),
            ..Default::default()
        };
        crate::tracing::scope::within(Some(&trace), async {
            let recall = crate::recall::memory::MemoryRecall::new(
                crate::observations::ObservationStore::new(pool.clone()),
            );
            let result = recall
                .run(&context, serde_json::json!({"query":"deploy"}))
                .await
                .unwrap();
            let value: serde_json::Value = serde_json::from_str(&result).unwrap();
            assert_eq!(value["guidance"].as_array().unwrap().len(), 1);
            loader
                .execute_with_context(
                    &context,
                    serde_json::json!({"action":"search","query":"writing"}),
                )
                .await
                .unwrap();
            let exposed: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM dream_exposures WHERE kind='skill'")
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(exposed, 0, "search returns summaries only");
            assert!(loader
                .execute_with_context(
                    &context,
                    serde_json::json!({"action":"load","name":"missing"})
                )
                .await
                .is_err());
            loader
                .execute_with_context(
                    &context,
                    serde_json::json!({"action":"load","name":"writing"}),
                )
                .await
                .unwrap();
        })
        .await;
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT kind,subject,version FROM dream_exposures ORDER BY kind")
                .fetch_all(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![
                (
                    "guidance".into(),
                    "g".into(),
                    rushdino_common::digest::sha256_hex(b"Check deploy logs")
                ),
                (
                    "skill".into(),
                    "writing".into(),
                    rushdino_common::digest::sha256_hex(bytes)
                ),
            ]
        );
    }

    #[tokio::test]
    async fn stores_distinct_versions_and_joins_only_the_owning_agent() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        insert(&pool, "t1", "bot", "skill", "review", "v1")
            .await
            .unwrap();
        insert(&pool, "t1", "bot", "skill", "review", "v1")
            .await
            .unwrap();
        insert(&pool, "t2", "bot", "skill", "review", "v2")
            .await
            .unwrap();
        insert(&pool, "t1", "other", "skill", "review", "v3")
            .await
            .unwrap();
        sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,trace_ids) VALUES('task','bot','a','b','completed','[\"t1\",\"t2\"]')")
            .execute(&pool).await.unwrap();
        let versions: Vec<String> = sqlx::query_scalar("SELECT DISTINCT e.version FROM dream_tasks t JOIN json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE t.task_id='task' ORDER BY e.version")
            .fetch_all(&pool).await.unwrap();
        assert_eq!(versions, ["v1", "v2"]);
        assert!(insert(&pool, "t", "bot", "search", "review", "v1")
            .await
            .is_err());
    }
}
